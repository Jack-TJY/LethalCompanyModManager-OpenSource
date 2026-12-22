using System;
using System.IO;
using System.Text;
using Newtonsoft.Json;
using Newtonsoft.Json.Linq;

namespace Lcmm.NavigatorBridge
{
    /// <summary>Message framing from docs/contracts/navigator-bridge.md section 2.</summary>
    internal static class Protocol
    {
        public const int Version = 1;
        public const int MaxHeader = 16 * 1024;
        public const int MaxPayload = 4 * 1024 * 1024;
        private static readonly UTF8Encoding Utf8 = new UTF8Encoding(false, true);

        public static byte[] Encode(object header, byte[] payload = null)
        {
            var json = Utf8.GetBytes(JsonConvert.SerializeObject(header));
            var length = payload?.Length ?? 0;
            if (json.Length == 0 || json.Length > MaxHeader || length > MaxPayload)
                throw new InvalidDataException("Bridge message exceeds its limits.");
            var message = new byte[8 + json.Length + length];
            WriteUInt32(message, 0, (uint)json.Length);
            WriteUInt32(message, 4, (uint)length);
            Buffer.BlockCopy(json, 0, message, 8, json.Length);
            if (length > 0)
                Buffer.BlockCopy(payload, 0, message, 8 + json.Length, length);
            return message;
        }

        /// <summary>Reads one message. Returns null when the peer closed the connection cleanly.</summary>
        public static JObject Read(Stream stream, out byte[] payload)
        {
            payload = null;
            var prefix = new byte[8];
            if (!ReadExactly(stream, prefix, 0, 8, allowEnd: true))
                return null;
            var headerLength = BitConverter.ToUInt32(prefix, 0);
            var payloadLength = BitConverter.ToUInt32(prefix, 4);
            if (headerLength == 0 || headerLength > MaxHeader || payloadLength > MaxPayload)
                throw new InvalidDataException("Bridge message exceeds its limits.");
            var header = new byte[headerLength];
            ReadExactly(stream, header, 0, header.Length, allowEnd: false);
            payload = new byte[payloadLength];
            ReadExactly(stream, payload, 0, payload.Length, allowEnd: false);
            JObject message;
            try
            {
                message = JToken.Parse(Utf8.GetString(header)) as JObject;
            }
            catch (Exception error) when (error is JsonException || error is DecoderFallbackException)
            {
                throw new InvalidDataException("Bridge message header is not JSON.");
            }
            if (message == null || message.Value<string>("type") == null)
                throw new InvalidDataException("Bridge message has no type.");
            return message;
        }

        private static bool ReadExactly(Stream stream, byte[] buffer, int offset, int count, bool allowEnd)
        {
            var read = 0;
            while (read < count)
            {
                var chunk = stream.Read(buffer, offset + read, count - read);
                if (chunk == 0)
                {
                    if (allowEnd && read == 0)
                        return false;
                    throw new EndOfStreamException();
                }
                read += chunk;
            }
            return true;
        }

        private static void WriteUInt32(byte[] buffer, int offset, uint value)
        {
            buffer[offset] = (byte)value;
            buffer[offset + 1] = (byte)(value >> 8);
            buffer[offset + 2] = (byte)(value >> 16);
            buffer[offset + 3] = (byte)(value >> 24);
        }
    }

    internal sealed class BridgeStatus
    {
        [JsonProperty("type")] public string Type = "status";
        [JsonProperty("phase")] public string Phase;
        [JsonProperty("radarTarget")] public string RadarTarget;
        [JsonProperty("screenMode")] public string ScreenMode;
        [JsonProperty("runInBackground")] public bool RunInBackground;
        [JsonProperty("capture")] public CaptureInfo Capture;
    }

    internal sealed class CaptureInfo
    {
        [JsonProperty("width")] public int Width;
        [JsonProperty("height")] public int Height;
        [JsonProperty("maxFps")] public int MaxFps;
    }
}
