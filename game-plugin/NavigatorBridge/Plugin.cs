using System;
using BepInEx;
using BepInEx.Configuration;
using BepInEx.Logging;
using HarmonyLib;
using UnityEngine;

namespace Lcmm.NavigatorBridge
{
    [BepInPlugin(Guid, Name, Version)]
    public sealed class Plugin : BaseUnityPlugin
    {
        public const string Guid = "io.github.jack-tjy.lcmm.navigatorbridge";
        public const string Name = "LCMM Navigator Bridge";
        public const string Version = "0.1.0";

        internal static ManualLogSource Log;
        internal static BridgeServer Server;

        private void Awake()
        {
            Log = Logger;
            var enabled = Config.Bind("General", "Enabled", true,
                "Stream the ship radar to the mod manager's Navigator Radar window.");
            var maxFps = Config.Bind("Capture", "MaxFramesPerSecond", 20,
                new ConfigDescription("Upper limit for radar frames sent to the manager.",
                    new AcceptableValueRange<int>(1, 30)));
            var quality = Config.Bind("Capture", "JpegQuality", 75,
                new ConfigDescription("JPEG quality of radar frames.",
                    new AcceptableValueRange<int>(30, 95)));
            var flip = Config.Bind("Capture", "FlipVertical", false,
                "Flip frames vertically if the radar appears upside down.");
            if (!enabled.Value)
            {
                Log.LogInfo("Navigator bridge is disabled in its config.");
                return;
            }

            // Keep the game simulating and rendering while the radar window has focus.
            Application.runInBackground = true;
            try
            {
                Server = BridgeServer.Start(Paths.BepInExRootPath, Version);
            }
            catch (Exception error)
            {
                Log.LogError("Navigator bridge could not start: " + error.GetType().Name);
                return;
            }

            new Harmony(Guid).PatchAll(typeof(MapCameraPatch));
            // BepInEx's own manager object can be destroyed by the game, so the capture loop gets its own.
            var host = new GameObject("LCMM.NavigatorBridge") { hideFlags = HideFlags.HideAndDontSave };
            DontDestroyOnLoad(host);
            host.AddComponent<MapCapture>().Configure(Server, maxFps.Value, quality.Value, flip.Value);
            Log.LogInfo("Navigator bridge is listening on the loopback interface.");
        }
    }
}
