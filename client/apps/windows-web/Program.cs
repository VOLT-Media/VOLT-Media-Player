using System.ComponentModel;

namespace Volt.Windows;

internal static class Program
{
    private const string DefaultServer = "http://127.0.0.1:7070";

    [STAThread]
    private static int Main(string[] args)
    {
        ApplicationConfiguration.Initialize();

        try
        {
            return Launch(args);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or Win32Exception)
        {
            ShowError(error.Message);
            return 1;
        }
    }

    private static int Launch(string[] args)
    {
        if (args.Length > 0 && args is not ["--configure"] && args is not ["--server", _])
        {
            ShowError("Use Volt.exe, Volt.exe --configure, or Volt.exe --server <URL>.");
            return 1;
        }

        var profileOverride = Environment.GetEnvironmentVariable("VOLT_WINDOWS_WEB_DATA_DIRECTORY");
        var dataDirectory = string.IsNullOrWhiteSpace(profileOverride)
            ? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "VOLT", "WindowsWeb")
            : Path.GetFullPath(profileOverride);
        var settingsPath = Path.Combine(dataDirectory, "server.txt");
        var playerUrl = File.Exists(settingsPath) ? ToPlayerUrl(File.ReadAllText(settingsPath)) : null;

        if (args is ["--server", var server])
        {
            playerUrl = ToPlayerUrl(server);
            if (playerUrl is null)
            {
                ShowError("Enter a complete HTTP or HTTPS server address.");
                return 1;
            }

            SaveServer(settingsPath, playerUrl);
        }

        using var window = new PlayerWindow(dataDirectory, settingsPath, playerUrl, args is ["--configure"]);
        Application.Run(window);
        return 0;
    }

    internal static void SaveServer(string settingsPath, Uri playerUrl)
    {
        var directory = Path.GetDirectoryName(settingsPath)!;
        Directory.CreateDirectory(directory);
        var temporaryPath = Path.Combine(directory, $"server-{Guid.NewGuid():N}.tmp");
        try
        {
            File.WriteAllText(temporaryPath, playerUrl.AbsoluteUri);
            File.Move(temporaryPath, settingsPath, overwrite: true);
        }
        finally
        {
            File.Delete(temporaryPath);
        }
    }

    private static Uri? ToPlayerUrl(string input)
    {
        input = input.Trim();
        // People type "192.168.1.50:7070". Plain HTTP is only for the home network.
        if (input.Length > 0 && !input.Contains("://", StringComparison.Ordinal))
            input = (Uri.TryCreate("http://" + input, UriKind.Absolute, out var bare) && IsHomeNetworkHost(bare.Host)
                ? "http://" : "https://") + input;
        if (!Uri.TryCreate(input, UriKind.Absolute, out var address)
            || address.Scheme is not ("http" or "https")
            || string.IsNullOrEmpty(address.Host)
            || address.UserInfo.Length > 0
            || address.Query.Length > 0
            || address.Fragment.Length > 0
            // Passwords and session tokens must never cross the internet unencrypted.
            || (address.Scheme == "http" && !IsHomeNetworkHost(address.IdnHost)))
        {
            return null;
        }

        var basePath = address.AbsolutePath.TrimEnd('/');
        var playerPath = basePath.EndsWith("/player", StringComparison.Ordinal)
            ? basePath + "/"
            : basePath + "/player/";
        return new UriBuilder(address) { Path = playerPath }.Uri;
    }

    /// <summary>
    /// This PC, a private, link-local or VPN-overlay IP address, or a home-network
    /// name (no dots, or .local, .lan, .home.arpa, .internal).
    /// </summary>
    internal static bool IsHomeNetworkHost(string rawHost)
    {
        var host = rawHost.Trim('[', ']').TrimEnd('.').ToLowerInvariant();
        if (System.Net.IPAddress.TryParse(host, out var ip))
        {
            if (System.Net.IPAddress.IsLoopback(ip))
                return true;
            if (ip.IsIPv4MappedToIPv6)
                ip = ip.MapToIPv4();
            if (ip.AddressFamily == System.Net.Sockets.AddressFamily.InterNetworkV6)
                return ip.IsIPv6LinkLocal || ip.IsIPv6UniqueLocal;
            var b = ip.GetAddressBytes();
            return b[0] == 10
                || (b[0] == 172 && b[1] >= 16 && b[1] <= 31)
                || (b[0] == 192 && b[1] == 168)
                || (b[0] == 169 && b[1] == 254)
                || (b[0] == 100 && b[1] >= 64 && b[1] <= 127);
        }
        if (host == "localhost" || !host.Contains('.'))
            return true;
        return new[] { ".local", ".lan", ".home.arpa", ".internal", ".localhost" }
            .Any(suffix => host.EndsWith(suffix, StringComparison.Ordinal));
    }

    internal static Uri? PromptForServer(IWin32Window owner, Uri? currentServer)
    {
        using var dialog = new Form
        {
            Text = "Connect to VOLT",
            AutoSize = true,
            AutoSizeMode = AutoSizeMode.GrowAndShrink,
            FormBorderStyle = FormBorderStyle.FixedDialog,
            MaximizeBox = false,
            MinimizeBox = false,
            StartPosition = FormStartPosition.CenterParent,
        };
        var content = new TableLayoutPanel
        {
            AutoSize = true,
            AutoSizeMode = AutoSizeMode.GrowAndShrink,
            ColumnCount = 1,
            Padding = new Padding(16),
        };
        var label = new Label { Text = "&VOLT server address", AutoSize = true };
        var address = new TextBox
        {
            Text = currentServer?.AbsoluteUri ?? DefaultServer,
            Width = 360,
            AccessibleName = "VOLT server address",
        };
        var buttons = new FlowLayoutPanel
        {
            AutoSize = true,
            FlowDirection = FlowDirection.RightToLeft,
            Dock = DockStyle.Fill,
            Margin = new Padding(0, 10, 0, 0),
        };
        var connect = new Button { Text = "Connect", AutoSize = true };
        var cancel = new Button { Text = "Cancel", AutoSize = true, DialogResult = DialogResult.Cancel };
        Uri? playerUrl = null;
        connect.Click += (_, _) =>
        {
            playerUrl = ToPlayerUrl(address.Text);
            if (playerUrl is null)
            {
                MessageBox.Show(dialog, "Enter a complete address, such as http://127.0.0.1:7070. Servers outside your home network need an https:// address.",
                    "VOLT", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                address.Focus();
                return;
            }

            dialog.DialogResult = DialogResult.OK;
        };
        buttons.Controls.Add(connect);
        buttons.Controls.Add(cancel);
        content.Controls.Add(label);
        content.Controls.Add(address);
        content.Controls.Add(buttons);
        dialog.Controls.Add(content);
        dialog.ActiveControl = address;
        dialog.AcceptButton = connect;
        dialog.CancelButton = cancel;
        return dialog.ShowDialog(owner) == DialogResult.OK ? playerUrl : null;
    }

    private static void ShowError(string message) =>
        MessageBox.Show(message, "VOLT", MessageBoxButtons.OK, MessageBoxIcon.Error);
}
