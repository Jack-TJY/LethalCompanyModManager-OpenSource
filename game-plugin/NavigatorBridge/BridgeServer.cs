using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using Newtonsoft.Json;
using Newtonsoft.Json.Linq;

namespace Lcmm.NavigatorBridge
{
    /// <summary>
    /// Loopback-only bridge server for one Navigator Radar client (docs/contracts/navigator-bridge.md).
    /// </summary>
    internal sealed class BridgeServer : IDisposable
    {
        private const int HandshakeTimeoutMs = 5000;
        private const int MaxPendingHandshakes = 4;

        private readonly TcpListener listener;
        private readonly string token;
        private readonly string discoveryPath;
        private readonly string modVersion;
        private readonly object gate = new object();
        private Session active;
        private int pendingHandshakes;
        private int disposed;
        private int statusRequested;
        private int gameVersion = -1;
        private long frameSequence;

        private BridgeServer(TcpListener listener, string token, string discoveryPath, string modVersion)
        {
            this.listener = listener;
            this.token = token;
            this.discoveryPath = discoveryPath;
            this.modVersion = modVersion;
        }

        public bool HasViewer => Volatile.Read(ref active) != null;

        public static BridgeServer Start(string bepInExRoot, string modVersion)
        {
            var bytes = new byte[32];
            using (var random = RandomNumberGenerator.Create())
                random.GetBytes(bytes);
            var token = ToHex(bytes);
            var listener = new TcpListener(IPAddress.Loopback, 0);
            listener.Start();
            try
            {
                var port = ((IPEndPoint)listener.LocalEndpoint).Port;
                var directory = Path.Combine(bepInExRoot, "lcmm");
                Directory.CreateDirectory(directory);
                var path = Path.Combine(directory, "navigator-bridge.json");
                var discovery = JsonConvert.SerializeObject(new
                {
                    protocol = Protocol.Version,
                    port,
                    token,
                    pid = Process.GetCurrentProcess().Id,
                });
                var temporary = path + ".tmp";
                File.WriteAllText(temporary, discovery, new UTF8Encoding(false));
                if (File.Exists(path))
                    File.Replace(temporary, path, null);
                else
                    File.Move(temporary, path);
                var server = new BridgeServer(listener, token, path, modVersion);
                new Thread(server.Accept) { IsBackground = true, Name = "LCMM navigator accept" }.Start();
                return server;
            }
            catch
            {
                listener.Stop();
                throw;
            }
        }

        /// <summary>Main thread: records the game build for the handshake.</summary>
        public void NoteGameVersion(int version) => Volatile.Write(ref gameVersion, version);

        /// <summary>Main thread: true once after a client connects, so it gets status immediately.</summary>
        public bool TakeStatusRequest() => Interlocked.Exchange(ref statusRequested, 0) != 0;

        public void PublishStatus(BridgeStatus status)
        {
            var session = Volatile.Read(ref active);
            if (session != null)
                session.SetStatus(Protocol.Encode(status));
        }

        public void PublishFrame(int width, int height, long capturedAtMs, byte[] jpeg)
        {
            var session = Volatile.Read(ref active);
            if (session == null || jpeg == null || jpeg.Length > Protocol.MaxPayload)
                return;
            var header = new
            {
                type = "map_frame",
                seq = Interlocked.Increment(ref frameSequence),
                width,
                height,
                format = "jpeg",
                capturedAtMs,
            };
            session.SetFrame(Protocol.Encode(header, jpeg));
        }

        public void Dispose()
        {
            if (Interlocked.Exchange(ref disposed, 1) != 0)
                return;
            try { listener.Stop(); } catch (SocketException) { }
            Volatile.Read(ref active)?.Close();
            try
            {
                // Only remove the discovery file this process wrote.
                if (File.Exists(discoveryPath) && File.ReadAllText(discoveryPath).Contains(token))
                    File.Delete(discoveryPath);
            }
            catch (Exception error) when (error is IOException || error is UnauthorizedAccessException) { }
        }

        private void Accept()
        {
            while (Volatile.Read(ref disposed) == 0)
            {
                TcpClient client;
                try
                {
                    client = listener.AcceptTcpClient();
                }
                catch (SocketException)
                {
                    continue;
                }
                catch (ObjectDisposedException)
                {
                    return;
                }
                catch (InvalidOperationException)
                {
                    return;
                }
                if (Interlocked.Increment(ref pendingHandshakes) > MaxPendingHandshakes)
                {
                    Interlocked.Decrement(ref pendingHandshakes);
                    client.Close();
                    continue;
                }
                new Thread(() => Serve(client)) { IsBackground = true, Name = "LCMM navigator client" }.Start();
            }
        }

        private void Serve(TcpClient client)
        {
            Session session = null;
            var handshaking = true;
            try
            {
                client.NoDelay = true;
                var stream = client.GetStream();
                stream.ReadTimeout = HandshakeTimeoutMs;
                stream.WriteTimeout = HandshakeTimeoutMs;
                JObject hello;
                try
                {
                    hello = Protocol.Read(stream, out _);
                }
                catch (IOException)
                {
                    TrySend(stream, Error("HANDSHAKE_TIMEOUT"));
                    return;
                }
                if (hello == null || hello.Value<string>("type") != "hello")
                    return;
                if (hello.Value<int?>("protocol") != Protocol.Version)
                {
                    TrySend(stream, Error("PROTOCOL_UNSUPPORTED"));
                    return;
                }
                if (!TokenMatches(hello.Value<string>("token")))
                {
                    TrySend(stream, Error("TOKEN_REJECTED"));
                    return;
                }
                session = new Session(stream);
                lock (gate)
                {
                    if (active != null || Volatile.Read(ref disposed) != 0)
                    {
                        session = null;
                        TrySend(stream, Error("BUSY"));
                        return;
                    }
                    var version = Volatile.Read(ref gameVersion);
                    session.EnqueueControl(Protocol.Encode(new
                    {
                        type = "hello_ack",
                        protocol = Protocol.Version,
                        modVersion,
                        gameVersion = version < 0 ? (int?)null : version,
                    }));
                    Volatile.Write(ref active, session);
                }
                handshaking = false;
                Interlocked.Decrement(ref pendingHandshakes);
                Interlocked.Exchange(ref statusRequested, 1);
                stream.ReadTimeout = Timeout.Infinite;
                session.StartWriter();
                while (true)
                {
                    var message = Protocol.Read(stream, out _);
                    if (message == null || message.Value<string>("type") == "bye")
                        break;
                    // Nothing else is implemented in protocol 1; refuse without acting on it.
                    session.EnqueueControl(Error("UNSUPPORTED_MESSAGE"));
                }
            }
            catch (Exception error) when (error is IOException || error is InvalidDataException
                                          || error is ObjectDisposedException || error is SocketException)
            {
            }
            finally
            {
                if (handshaking)
                    Interlocked.Decrement(ref pendingHandshakes);
                if (session != null)
                {
                    lock (gate)
                    {
                        if (active == session)
                            Volatile.Write(ref active, null);
                    }
                    session.Close();
                }
                client.Close();
            }
        }

        private bool TokenMatches(string candidate)
        {
            if (candidate == null || candidate.Length != token.Length)
                return false;
            var difference = 0;
            for (var i = 0; i < token.Length; i++)
                difference |= token[i] ^ candidate[i];
            return difference == 0;
        }

        private static byte[] Error(string code) => Protocol.Encode(new { type = "error", code });

        private static void TrySend(Stream stream, byte[] message)
        {
            try
            {
                stream.Write(message, 0, message.Length);
            }
            catch (Exception error) when (error is IOException || error is ObjectDisposedException) { }
        }

        private static string ToHex(byte[] bytes)
        {
            var text = new StringBuilder(bytes.Length * 2);
            foreach (var value in bytes)
                text.Append(value.ToString("x2"));
            return text.ToString();
        }

        /// <summary>
        /// Outgoing side of one client. Keeps queued control messages, the latest status
        /// and only the latest frame, so a slow client drops frames instead of building a backlog.
        /// </summary>
        private sealed class Session
        {
            private readonly Stream stream;
            private readonly object gate = new object();
            private readonly Queue<byte[]> control = new Queue<byte[]>();
            private readonly AutoResetEvent signal = new AutoResetEvent(false);
            private byte[] status;
            private byte[] frame;
            private bool closed;

            public Session(Stream stream) => this.stream = stream;

            public void EnqueueControl(byte[] message)
            {
                lock (gate)
                {
                    if (control.Count < 16)
                        control.Enqueue(message);
                }
                signal.Set();
            }

            public void SetStatus(byte[] message)
            {
                lock (gate)
                    status = message;
                signal.Set();
            }

            public void SetFrame(byte[] message)
            {
                lock (gate)
                    frame = message;
                signal.Set();
            }

            public void StartWriter() =>
                new Thread(Write) { IsBackground = true, Name = "LCMM navigator writer" }.Start();

            public void Close()
            {
                lock (gate)
                {
                    if (closed)
                        return;
                    closed = true;
                }
                signal.Set();
                try { stream.Close(); } catch (IOException) { }
            }

            private void Write()
            {
                try
                {
                    while (true)
                    {
                        signal.WaitOne();
                        while (true)
                        {
                            byte[] next;
                            lock (gate)
                            {
                                if (closed)
                                    return;
                                if (control.Count > 0)
                                    next = control.Dequeue();
                                else if (status != null)
                                {
                                    next = status;
                                    status = null;
                                }
                                else if (frame != null)
                                {
                                    next = frame;
                                    frame = null;
                                }
                                else
                                    break;
                            }
                            stream.Write(next, 0, next.Length);
                        }
                    }
                }
                catch (Exception error) when (error is IOException || error is ObjectDisposedException)
                {
                    Close();
                }
            }
        }
    }
}
