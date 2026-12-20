using System;
using System.Collections;
using System.Threading;
using UnityEngine;
using UnityEngine.Experimental.Rendering;
using UnityEngine.Rendering;

namespace Lcmm.NavigatorBridge
{
    /// <summary>
    /// Reads the radar render texture back from the GPU and encodes it off the main thread.
    /// Frames are dropped, never queued, while a readback or encode is still running.
    /// </summary>
    internal sealed class MapCapture : MonoBehaviour
    {
        private BridgeServer server;
        private float interval;
        private int maxFps;
        private int quality;
        private bool flip;
        private float lastCapture;
        private float lastStatus = -1f;
        private bool readbackPending;
        private int encoding;
        private byte[] spare;
        private bool encodeFailureLogged;

        public void Configure(BridgeServer bridge, int framesPerSecond, int jpegQuality, bool flipVertical)
        {
            server = bridge;
            maxFps = Mathf.Clamp(framesPerSecond, 1, 30);
            interval = 1f / maxFps;
            quality = Mathf.Clamp(jpegQuality, 30, 95);
            flip = flipVertical;
        }

        private IEnumerator Start()
        {
            var endOfFrame = new WaitForEndOfFrame();
            while (true)
            {
                yield return endOfFrame;
                TryCapture();
            }
        }

        private void Update()
        {
            if (server == null)
                return;
            // Some code paths reset this flag; the radar must keep working while the game is unfocused.
            if (!Application.runInBackground)
                Application.runInBackground = true;
            var now = Time.unscaledTime;
            if (server.TakeStatusRequest() || now - lastStatus >= 1f)
            {
                lastStatus = now;
                var network = GameNetworkManager.Instance;
                if (network != null)
                    server.NoteGameVersion(network.gameVersionNum);
                server.PublishStatus(BuildStatus());
            }
        }

        private void OnApplicationQuit() => server?.Dispose();

        private void OnDestroy() => server?.Dispose();

        private static RenderTexture MapTexture()
        {
            var round = StartOfRound.Instance;
            if (round == null || round.mapScreen == null || round.mapScreen.mapCamera == null)
                return null;
            return round.mapScreen.mapCamera.targetTexture;
        }

        private void TryCapture()
        {
            if (server == null || !server.HasViewer || readbackPending || Volatile.Read(ref encoding) != 0)
                return;
            var now = Time.unscaledTime;
            if (now - lastCapture < interval)
                return;
            var texture = MapTexture();
            if (texture == null)
                return;
            lastCapture = now;
            readbackPending = true;
            AsyncGPUReadback.Request(texture, 0, TextureFormat.RGBA32, OnReadback);
        }

        private void OnReadback(AsyncGPUReadbackRequest request)
        {
            readbackPending = false;
            if (request.hasError || server == null || !server.HasViewer)
                return;
            var width = request.width;
            var height = request.height;
            var data = request.GetData<byte>();
            var pixels = spare != null && spare.Length == data.Length ? spare : new byte[data.Length];
            spare = null;
            data.CopyTo(pixels);
            var captured = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
            Volatile.Write(ref encoding, 1);
            ThreadPool.QueueUserWorkItem(_ => Encode(pixels, width, height, captured));
        }

        private void Encode(byte[] pixels, int width, int height, long captured)
        {
            try
            {
                if (flip)
                    FlipRows(pixels, width * 4, height);
                var jpeg = ImageConversion.EncodeArrayToJPG(pixels, GraphicsFormat.R8G8B8A8_UNorm,
                    (uint)width, (uint)height, 0, quality);
                server.PublishFrame(width, height, captured, jpeg);
            }
            catch (Exception error)
            {
                if (!encodeFailureLogged)
                {
                    encodeFailureLogged = true;
                    Plugin.Log.LogWarning("Navigator bridge could not encode a radar frame: " + error.GetType().Name);
                }
            }
            finally
            {
                spare = pixels;
                Volatile.Write(ref encoding, 0);
            }
        }

        private static void FlipRows(byte[] pixels, int stride, int height)
        {
            var row = new byte[stride];
            for (int top = 0, bottom = height - 1; top < bottom; top++, bottom--)
            {
                Buffer.BlockCopy(pixels, top * stride, row, 0, stride);
                Buffer.BlockCopy(pixels, bottom * stride, pixels, top * stride, stride);
                Buffer.BlockCopy(row, 0, pixels, bottom * stride, stride);
            }
        }

        private BridgeStatus BuildStatus()
        {
            var status = new BridgeStatus
            {
                Phase = "menu",
                ScreenMode = ScreenModeName(Screen.fullScreenMode),
                RunInBackground = Application.runInBackground,
            };
            var round = StartOfRound.Instance;
            if (round == null)
                return status;
            status.Phase = round.inShipPhase ? "orbit" : round.shipHasLanded ? "landed" : "transit";
            var map = round.mapScreen;
            if (map != null && map.radarTargets != null
                && map.targetTransformIndex >= 0 && map.targetTransformIndex < map.radarTargets.Count)
                status.RadarTarget = map.radarTargets[map.targetTransformIndex]?.name;
            var texture = MapTexture();
            if (texture != null)
                status.Capture = new CaptureInfo { Width = texture.width, Height = texture.height, MaxFps = maxFps };
            return status;
        }

        private static string ScreenModeName(FullScreenMode mode)
        {
            switch (mode)
            {
                case FullScreenMode.ExclusiveFullScreen: return "exclusive_fullscreen";
                case FullScreenMode.FullScreenWindow: return "fullscreen_window";
                case FullScreenMode.MaximizedWindow: return "maximized_window";
                default: return "windowed";
            }
        }
    }
}
