using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;

namespace Volt.ServerTray;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        // A separate hidden console contains only this tray and its child. Never
        // attach to another server's console or send a machine-wide signal.
        NativeConsole.CreateOwnedConsole();
        if (args.Length == 2 && args[0] == "--test-child")
            return SelfTest.RunChild(args[1]);
        if (args.Length == 2 && args[0] == "--self-test")
            return SelfTest.Run(args[1]);
        if (args.Length == 4 && args[0] == "--self-test-server")
            return SelfTest.RunServer(args[1], args[2], int.Parse(args[3]));
        ApplicationConfiguration.Initialize();
        try
        {
            var settings = Settings.Parse(args);
            using var singleton = new Mutex(true, settings.MutexName, out var created);
            if (!created) { Open(settings.AdminUrl); return 0; }
            using var tray = new TrayContext(settings);
            Application.Run(tray);
            return 0;
        }
        catch (Exception error)
        {
            MessageBox.Show(error.Message, "Volt Server", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        }
    }
    internal static void Open(string target)
    {
        try { Process.Start(new ProcessStartInfo(target) { UseShellExecute = true })?.Dispose(); }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or FileNotFoundException or InvalidOperationException)
        {
            // For example, no log exists yet when another program already holds the port.
            MessageBox.Show($"Windows could not open {target}.\n\n{error.Message}", "Volt Server", MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }
    }
}

internal sealed record Settings(string DataDirectory, int Port)
{
    internal static string SmgEndpoint(string? configured) => configured ?? "https://smg.scryer.media/";
    internal string AdminUrl => $"http://127.0.0.1:{Port}/admin/";
    internal string PlayerUrl => $"http://127.0.0.1:{Port}/player/";
    internal string MutexName => "Local\\VoltServer-" + Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(DataDirectory.ToUpperInvariant())))[..24];
    internal static Settings Parse(string[] args)
    {
        var data = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Volt", "Server");
        var port = 7070;
        for (var index = 0; index < args.Length; index++)
        {
            if (index + 1 >= args.Length) throw new ArgumentException("Expected a value for " + args[index]);
            switch (args[index++])
            {
                case "--data-dir": data = Path.GetFullPath(args[index]); break;
                case "--port" when int.TryParse(args[index], out var parsed) && parsed is > 0 and < 65536: port = parsed; break;
                default: throw new ArgumentException("Use Volt_Server.exe [--port 7070] [--data-dir <folder>].");
            }
        }
        return new Settings(Path.GetFullPath(data), port);
    }
}

internal sealed class ServerProcess : IDisposable
{
    private Process? child;
    private readonly object logGate = new();
    private StreamWriter? log;
    internal bool Running => child is { HasExited: false };
    internal bool OwnsProcess => child != null;
    internal int? ExitCode => child is { HasExited: true } ? child.ExitCode : null;
    internal void Start(string executable, IEnumerable<string> arguments, string directory, IDictionary<string, string>? environment = null)
    {
        if (Running) return;
        if (!File.Exists(executable)) throw new FileNotFoundException("The Volt server program is missing. Extract the complete server package.", executable);
        Dispose();
        Directory.CreateDirectory(directory);
        var logPath = Path.Combine(directory, "server.log");
        // Keep one previous log so a server that runs for years cannot fill the disk.
        if (File.Exists(logPath) && new FileInfo(logPath).Length > 10 * 1024 * 1024)
            File.Move(logPath, Path.Combine(directory, "server.previous.log"), overwrite: true);
        log = new StreamWriter(logPath, append: true) { AutoFlush = true };
        var info = new ProcessStartInfo(executable)
        {
            UseShellExecute = false, CreateNoWindow = false,
            // Stopping the server must not reach anything else in this console. An installer
            // that is closing VOLT joins it, and would be stopped halfway through the update.
            CreateNewProcessGroup = true,
            WorkingDirectory = directory,
            RedirectStandardOutput = true, RedirectStandardError = true,
            WindowStyle = ProcessWindowStyle.Hidden
        };
        foreach (var argument in arguments) info.ArgumentList.Add(argument);
        if (environment != null) foreach (var pair in environment) info.Environment[pair.Key] = pair.Value;
        child = new Process { StartInfo = info, EnableRaisingEvents = true };
        child.OutputDataReceived += (_, e) => WriteLog(e.Data);
        child.ErrorDataReceived += (_, e) => WriteLog(e.Data);
        child.Start();
        child.BeginOutputReadLine();
        child.BeginErrorReadLine();
    }
    private void WriteLog(string? value) { if (value != null) lock (logGate) log?.WriteLine(value); }
    internal async Task<bool> StopAsync()
    {
        var owned = child;
        if (owned == null || owned.HasExited) return true;
        if (!NativeConsole.SignalBreak(owned.Id)) throw new InvalidOperationException("Windows could not ask Volt to stop. The server is still running.");
        try { await owned.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(30)); return true; }
        catch (TimeoutException) { return false; } // Never force-kill database work or unrelated processes.
    }
    public void Dispose()
    {
        child?.Dispose(); child = null;
        lock (logGate) { log?.Dispose(); log = null; }
    }
}

internal sealed class TrayContext : ApplicationContext
{
    private readonly Settings settings;
    private readonly ServerProcess server = new();
    private readonly NotifyIcon icon;
    private readonly ToolStripMenuItem status = new("Starting Volt…") { Enabled = false };
    private readonly ToolStripMenuItem start = new("Start server");
    private readonly ToolStripMenuItem stop = new("Stop server");
    private readonly System.Windows.Forms.Timer timer = new() { Interval = 2500 };
    private bool busy;
    private bool external;
    private bool probing;
    private bool disposed;
    private readonly HttpClient http = new() { Timeout = TimeSpan.FromSeconds(2) };
    private readonly CloseRequestWindow closeRequests;
    internal TrayContext(Settings settings)
    {
        this.settings = settings;
        closeRequests = new CloseRequestWindow(CloseForWindows);
        CloseRequestWindow.RestartAfterUpdate(settings);
        Directory.CreateDirectory(settings.DataDirectory);
        var menu = new ContextMenuStrip();
        menu.Items.Add(status);
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add("Open server settings", null, (_, _) => Program.Open(settings.AdminUrl));
        menu.Items.Add("Open Volt player", null, (_, _) => Program.Open(settings.PlayerUrl));
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add(start); menu.Items.Add(stop);
        menu.Items.Add("Open server data", null, (_, _) => Program.Open(settings.DataDirectory));
        menu.Items.Add("Open logs", null, (_, _) => Program.Open(Path.Combine(settings.DataDirectory, "server.log")));
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add("Quit", null, async (_, _) => await QuitAsync());
        icon = new NotifyIcon { Icon = Icon.ExtractAssociatedIcon(Environment.ProcessPath!) ?? SystemIcons.Application, Text = "Volt Server", ContextMenuStrip = menu, Visible = true };
        icon.DoubleClick += (_, _) => Program.Open(settings.AdminUrl);
        start.Click += async (_, _) => await StartAsync();
        stop.Click += async (_, _) => await StopAsync();
        timer.Tick += async (_, _) => await RefreshAsync();
        timer.Start();
        _ = StartAsync();
    }
    private async Task StartAsync()
    {
        if (busy || server.Running) return;
        busy = true;
        try
        {
            if (PortInUse(settings.Port))
            {
                external = true;
                status.Text = "Port in use — existing server left running";
                icon.ShowBalloonTip(5000, "Volt Server", "Another program is using this port. Volt has left it running. Use its existing window or choose a different --port.", ToolTipIcon.Info);
                return;
            }
            external = false;
            var environment = new Dictionary<string, string>
            {
                ["VOLT_DATABASE_PATH"] = Path.Combine(settings.DataDirectory, "volt.sqlite3"),
                ["VOLT_DB_URL"] = "",
                ["VOLT_DB_PATH"] = "",
                ["VOLT_SMG_BASE_URL"] = Settings.SmgEndpoint(Environment.GetEnvironmentVariable("VOLT_SMG_BASE_URL")),
                ["VOLT_SEARCH_DATA_DIR"] = Path.Combine(settings.DataDirectory, "search", "meili"),
                ["VOLT_PLAYBACK_HLS_ROOT_DIR"] = Path.Combine(settings.DataDirectory, "playback", "hls"),
                ["VOLT_SUBTITLE_ARTIFACTS_DIR"] = Path.Combine(settings.DataDirectory, "artifacts", "subtitles"),
                ["VOLT_TRICKPLAY_ARTIFACTS_DIR"] = Path.Combine(settings.DataDirectory, "artifacts", "trickplay"),
                ["VOLT_WEB_ASSET_DIR"] = Path.Combine(AppContext.BaseDirectory, "resources", "web"),
                ["VOLT_MEDIA_TOOLS_BUNDLE_DIR"] = Path.Combine(AppContext.BaseDirectory, "resources", "media-tools"),
                ["VOLT_MEDIA_FIXTURE_DIR"] = Path.Combine(AppContext.BaseDirectory, "resources", "media-fixtures")
            };
            server.Start(Path.Combine(AppContext.BaseDirectory, "volt.exe"), new[] { "serve", "--listen", $"0.0.0.0:{settings.Port}" }, settings.DataDirectory, environment);
            status.Text = "Starting Volt…";
            await RefreshAsync();
        }
        catch (Exception error) { status.Text = "Could not start"; ShowError(error.Message); }
        finally { busy = false; UpdateActions(); }
    }
    private static bool PortInUse(int port)
    {
        // Binding the wildcard catches loopback and LAN listeners, not just HTTP.
        try { var probe = new TcpListener(IPAddress.Any, port); probe.Start(); probe.Stop(); return false; }
        catch (SocketException) { return true; }
    }
    private async Task RefreshAsync()
    {
        if (probing || busy || disposed) return;
        probing = true;
        try
        {
            if (server.Running)
            {
                try
                {
                    using var response = await http.GetAsync($"http://127.0.0.1:{settings.Port}/health");
                    if (disposed || busy) return;
                    status.Text = response.IsSuccessStatusCode ? $"Running · port {settings.Port}" : "Starting Volt…";
                }
                catch (HttpRequestException) { if (!disposed && !busy) status.Text = "Starting Volt…"; }
                catch (TaskCanceledException) { if (!disposed && !busy) status.Text = "Starting Volt…"; }
                catch (ObjectDisposedException) when (disposed) { return; }
            }
            else if (!external) status.Text = server.ExitCode is not (null or 0) ? "Stopped unexpectedly — see logs" : "Server stopped";
            if (disposed) return;
            icon.Text = "Volt Server · " + (server.Running ? "Running" : external ? "Port in use" : "Stopped");
            UpdateActions();
        }
        finally { probing = false; }
    }
    private void UpdateActions() { start.Enabled = !busy && !server.Running; stop.Enabled = !busy && server.Running; }
    private async Task<bool> StopAsync()
    {
        if (busy) return false;
        busy = true; UpdateActions(); status.Text = "Finishing streams and stopping…";
        try
        {
            var stopped = await server.StopAsync();
            if (!stopped) ShowError("Volt is still finishing active work. Wait a moment, then try Stop again. No process was forced to close.");
            return stopped;
        }
        catch (Exception error) { ShowError(error.Message); return false; }
        finally { busy = false; await RefreshAsync(); }
    }
    private async Task QuitAsync()
    {
        if (server.Running && MessageBox.Show("Stop your Volt server and quit? Other devices will disconnect.", "Volt Server", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
        if (!await StopAsync()) return;
        timer.Stop(); icon.Visible = false; ExitThread();
    }
    /// <summary>An installer that replaces VOLT, or Windows shutting down, doesn't wait for an answer.</summary>
    private void CloseForWindows()
    {
        if (disposed) return;
        timer.Stop(); icon.Visible = false;
        try { Task.Run(server.StopAsync).Wait(TimeSpan.FromSeconds(25)); }
        catch (AggregateException) { } // The server ended first, or Windows ends it.
        ExitThread();
    }
    private static void ShowError(string text) => MessageBox.Show(text, "Volt Server", MessageBoxButtons.OK, MessageBoxIcon.Error);
    protected override void Dispose(bool disposing)
    {
        if (disposing) { disposed = true; closeRequests.DestroyHandle(); timer.Dispose(); icon.Dispose(); server.Dispose(); http.Dispose(); }
        base.Dispose(disposing);
    }
}

/// <summary>
/// A tray icon has no window that installers and Windows can ask to close, so without this one an
/// update finds VOLT's files in use.
/// </summary>
internal sealed class CloseRequestWindow : NativeWindow
{
    private const int WmClose = 0x0010, WmEndSession = 0x0016;
    private readonly Action close;
    internal CloseRequestWindow(Action close) { this.close = close; CreateHandle(new CreateParams { Caption = "Volt Server" }); }
    protected override void WndProc(ref Message message)
    {
        if (message.Msg == WmClose || (message.Msg == WmEndSession && message.WParam != IntPtr.Zero)) { close(); return; }
        base.WndProc(ref message);
    }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] private static extern int RegisterApplicationRestart(string arguments, int flags);
    /// <summary>Lets an installer that closed VOLT open it again. Not after a crash, a hang or a restart of Windows.</summary>
    internal static void RestartAfterUpdate(Settings settings) =>
        _ = RegisterApplicationRestart($"--port {settings.Port} --data-dir \"{settings.DataDirectory.TrimEnd('\\')}\"", 1 | 2 | 8);
}

internal static class NativeConsole
{
    internal delegate bool Handler(uint signal);
    private static readonly Handler IgnoreOwnSignal = _ => true;
    [DllImport("kernel32.dll")] private static extern bool AllocConsole();
    [DllImport("kernel32.dll")] private static extern bool FreeConsole();
    [DllImport("kernel32.dll")] private static extern bool AttachConsole(uint processId);
    [DllImport("kernel32.dll")] private static extern IntPtr GetConsoleWindow();
    [DllImport("user32.dll")] private static extern bool ShowWindow(IntPtr window, int command);
    [DllImport("kernel32.dll")] internal static extern bool SetConsoleCtrlHandler(Handler handler, bool add);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GenerateConsoleCtrlEvent(uint signal, uint group);
    internal static void CreateOwnedConsole()
    {
        // The test child must share the tray's console, just like volt.exe.
        if (Environment.GetCommandLineArgs().Contains("--test-child"))
        {
            // WinExe test children do not automatically inherit a console.
            // Attach only to this test process's own parent; normal volt.exe is
            // a console executable and inherits the private console directly.
            AttachConsole(0xffffffff);
            return;
        }
        FreeConsole();
        if (!AllocConsole()) throw new InvalidOperationException("Could not create Volt's private control console.");
        ShowWindow(GetConsoleWindow(), 0);
        SetConsoleCtrlHandler(IgnoreOwnSignal, true);
    }
    internal static bool SignalBreak(int processGroup) => GenerateConsoleCtrlEvent(1, (uint)processGroup);
}

internal static class SelfTest
{
    internal static int RunServer(string directory, string executable, int port)
    {
        Directory.CreateDirectory(directory);
        var result = Path.Combine(directory, "result.txt");
        try
        {
            if (Directory.EnumerateFileSystemEntries(directory).Any()) throw new Exception("Real-server tests require a new, empty data folder.");
            var probe = new TcpListener(IPAddress.Loopback, port);
            probe.Start(); probe.Stop();
            using var server = new ServerProcess();
            server.Start(Path.GetFullPath(executable), new[] { "serve", "--listen", $"127.0.0.1:{port}" }, directory,
                new Dictionary<string, string> {
                    ["VOLT_DATABASE_PATH"] = Path.Combine(directory, "volt.sqlite3"),
                    ["VOLT_DB_URL"] = "",
                    ["VOLT_DB_PATH"] = "",
                    ["VOLT_SEARCH_ENABLED"] = "false",
                    ["VOLT_SMG_BASE_URL"] = "",
                    ["VOLT_PLAYBACK_HLS_ROOT_DIR"] = Path.Combine(directory, "hls")
                });
            using var http = new HttpClient { Timeout = TimeSpan.FromSeconds(2) };
            var deadline = DateTime.UtcNow.AddSeconds(45);
            var healthy = false;
            while (server.Running && DateTime.UtcNow < deadline)
            {
                try { using var response = http.GetAsync($"http://127.0.0.1:{port}/health").GetAwaiter().GetResult(); healthy = response.IsSuccessStatusCode; }
                catch (HttpRequestException) { }
                catch (TaskCanceledException) { }
                if (healthy) break;
                Thread.Sleep(250);
            }
            var stopped = server.StopAsync().GetAwaiter().GetResult();
            if (!healthy || !stopped || server.ExitCode != 0) throw new Exception($"Real server: healthy={healthy}, stopped={stopped}, exit={server.ExitCode}");
            File.WriteAllText(result, "PASS: real server health on isolated database/port; graceful CTRL_BREAK shutdown; exit 0. No SMG endpoint configured.");
            return 0;
        }
        catch (Exception error) { File.WriteAllText(result, "FAIL: " + error); return 1; }
    }

    internal static int RunChild(string directory)
    {
        using var stopped = new ManualResetEventSlim();
        NativeConsole.Handler handler = signal => { if (signal == 1) { stopped.Set(); return true; } return false; };
        NativeConsole.SetConsoleCtrlHandler(handler, true);
        File.WriteAllText(Path.Combine(directory, "ready"), "ready");
        if (!stopped.Wait(TimeSpan.FromSeconds(45))) return 2;
        File.WriteAllText(Path.Combine(directory, "stopped"), "graceful");
        GC.KeepAlive(handler);
        return 0;
    }
    internal static int Run(string directory)
    {
        Directory.CreateDirectory(directory);
        var result = Path.Combine(directory, "result.txt");
        try
        {
            var defaults = Settings.Parse(Array.Empty<string>());
            if (defaults.Port != 7070 || !defaults.AdminUrl.EndsWith("/admin/")) throw new Exception("Default configuration failed.");
            if (Settings.SmgEndpoint(null) != "https://smg.scryer.media/" ||
                Settings.SmgEndpoint("") != "" ||
                Settings.SmgEndpoint("https://metadata.example.test") != "https://metadata.example.test")
                throw new Exception("Metadata endpoint defaults/overrides failed.");
            foreach (var invalid in new[] { "0", "65536", "junk" })
            {
                try { Settings.Parse(new[] { "--port", invalid }); throw new Exception("Invalid port accepted."); }
                catch (ArgumentException) { }
            }
            using var child = new ServerProcess();
            child.Start(Environment.ProcessPath!, new[] { "--test-child", directory }, directory);
            var deadline = DateTime.UtcNow.AddSeconds(15);
            while (!File.Exists(Path.Combine(directory, "ready")) && DateTime.UtcNow < deadline) Thread.Sleep(50);
            if (!child.Running || !File.Exists(Path.Combine(directory, "ready"))) throw new Exception("Child did not start.");
            if (!child.StopAsync().GetAwaiter().GetResult() || !File.Exists(Path.Combine(directory, "stopped"))) throw new Exception("Graceful child shutdown failed.");
            if (child.ExitCode != 0) throw new Exception("Child returned a failure.");
            File.WriteAllText(result, "PASS: defaults, explicit/disabled/custom metadata endpoints, invalid ports, owned process startup, graceful CTRL_BREAK shutdown, clean child exit.");
            return 0;
        }
        catch (Exception error) { File.WriteAllText(result, "FAIL: " + error); return 1; }
    }
}
