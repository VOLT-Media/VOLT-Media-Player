using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace Volt.Windows;

internal sealed class PlayerWindow : Form
{
    private readonly string dataDirectory;
    private readonly string settingsPath;
    private readonly bool configureOnStart;
    private WebView2 browser = CreateBrowser();
    private readonly VoltTitleBar titleBar;
    private readonly Button chooseServer = new PillButton("Change server…", primary: false);
    private readonly Button openPlayer = new PillButton("Retry", primary: true);
    private readonly Panel statusPanel = new() { Dock = DockStyle.Fill };
    private readonly Label statusMessage = new()
    {
        Anchor = AnchorStyles.None,
        AutoSize = true,
        Font = new Font("Segoe UI", 11),
        TextAlign = ContentAlignment.MiddleCenter,
    };
    private Uri? playerUrl;
    private bool openingPlayer;
    private bool replaceBrowserOnRetry;
    private ulong activeNavigation;
    private FormWindowState? beforeFullscreen;
    private readonly Icon? productIcon = Icon.ExtractAssociatedIcon(Application.ExecutablePath);

    internal PlayerWindow(string dataDirectory, string settingsPath, Uri? playerUrl, bool configureOnStart)
    {
        this.dataDirectory = dataDirectory;
        this.settingsPath = settingsPath;
        this.playerUrl = playerUrl;
        this.configureOnStart = configureOnStart;

        Text = "Volt";
        Icon = productIcon;
        FormBorderStyle = FormBorderStyle.None;
        ClientSize = new Size(1200, 760);
        MinimumSize = new Size(600, 400);
        StartPosition = FormStartPosition.CenterScreen;
        titleBar = new VoltTitleBar(
            () => WindowState = FormWindowState.Minimized,
            () => WindowState = WindowState == FormWindowState.Maximized
                ? FormWindowState.Normal
                : FormWindowState.Maximized,
            Close)
        {
            Dock = DockStyle.Top,
        };

        chooseServer.Click += async (_, _) => await SelectServerAsync();
        openPlayer.Click += async (_, _) => await OpenPlayerAsync();
        browser.KeyDown += BrowserKeyDown;
        var actions = new FlowLayoutPanel { Anchor = AnchorStyles.None, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink };
        actions.Controls.Add(openPlayer);
        actions.Controls.Add(chooseServer);
        statusMessage.MaximumSize = new Size(LogicalToDeviceUnits(520), 0);
        statusMessage.Margin = new Padding(0, 0, 0, LogicalToDeviceUnits(16));
        var status = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 4 };
        status.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        status.RowStyles.Add(new RowStyle(SizeType.Percent, 50));
        status.RowStyles.Add(new RowStyle());
        status.RowStyles.Add(new RowStyle());
        status.RowStyles.Add(new RowStyle(SizeType.Percent, 50));
        status.Controls.Add(statusMessage, 0, 1);
        status.Controls.Add(actions, 0, 2);
        statusPanel.Controls.Add(status);
        Controls.Add(browser);
        Controls.Add(statusPanel);
        Controls.Add(titleBar);
        UpdateFrameLayout();
        ShowStatus("Choose a server to connect to Volt.");
    }

    protected override CreateParams CreateParams
    {
        get
        {
            const int caption = 0x00C00000;
            const int systemMenu = 0x00080000;
            const int sizingFrame = 0x00040000;
            const int minimizeBox = 0x00020000;
            const int maximizeBox = 0x00010000;
            var parameters = base.CreateParams;
            parameters.Style |= caption | systemMenu | sizingFrame | minimizeBox | maximizeBox;
            return parameters;
        }
    }

    protected override void WndProc(ref Message message)
    {
        const int getMinMaxInfo = 0x0024;
        const int calculateNonClientArea = 0x0083;
        const int hitTest = 0x0084;

        switch (message.Msg)
        {
            case calculateNonClientArea:
                // Allocate the entire HWND to our client controls while keeping the native window commands.
                if (IsZoomed(message.HWnd))
                {
                    // Windows may extend a maximized sizing frame outside the monitor's work area.
                    var frame = Marshal.PtrToStructure<NativeRectangle>(message.LParam);
                    var clientBounds = Rectangle.FromLTRB(frame.Left, frame.Top, frame.Right, frame.Bottom);
                    var display = Screen.FromRectangle(clientBounds);
                    clientBounds.Intersect(beforeFullscreen is null ? display.WorkingArea : display.Bounds);
                    Marshal.StructureToPtr(new NativeRectangle(clientBounds), message.LParam, fDeleteOld: false);
                }
                message.Result = 0;
                return;
            case getMinMaxInfo:
                base.WndProc(ref message);
                var monitor = Screen.FromHandle(message.HWnd);
                var bounds = beforeFullscreen is null ? monitor.WorkingArea : monitor.Bounds;
                var limits = Marshal.PtrToStructure<WindowLimits>(message.LParam);
                limits.MaxPosition = new Point(bounds.Left - monitor.Bounds.Left, bounds.Top - monitor.Bounds.Top);
                limits.MaxSize = bounds.Size;
                Marshal.StructureToPtr(limits, message.LParam, fDeleteOld: false);
                return;
            case hitTest:
                var coordinates = message.LParam.ToInt64();
                var screenPoint = new Point(unchecked((short)coordinates), unchecked((short)(coordinates >> 16)));
                var clientPoint = PointToClient(screenPoint);
                if (ClientRectangle.Contains(clientPoint))
                {
                    message.Result = (nint)HitTestFrame(clientPoint);
                    return;
                }
                break;
        }

        base.WndProc(ref message);
    }

    [DllImport("user32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsZoomed(nint window);

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeRectangle(Rectangle bounds)
    {
        public int Left = bounds.Left;
        public int Top = bounds.Top;
        public int Right = bounds.Right;
        public int Bottom = bounds.Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct WindowLimits
    {
        public Point Reserved;
        public Size MaxSize;
        public Point MaxPosition;
        public Size MinTrackSize;
        public Size MaxTrackSize;
    }

    private enum FrameHit
    {
        Client = 1,
        Caption = 2,
        Left = 10,
        Right = 11,
        Top = 12,
        TopLeft = 13,
        TopRight = 14,
        Bottom = 15,
        BottomLeft = 16,
        BottomRight = 17,
    }

    private FrameHit HitTestFrame(Point point)
    {
        var grip = Padding.Left;
        if (grip > 0)
        {
            var left = point.X < grip;
            var right = point.X >= ClientSize.Width - grip;
            if (point.Y < grip)
                return left ? FrameHit.TopLeft : right ? FrameHit.TopRight : FrameHit.Top;
            if (point.Y >= ClientSize.Height - grip)
                return left ? FrameHit.BottomLeft : right ? FrameHit.BottomRight : FrameHit.Bottom;
            if (left)
                return FrameHit.Left;
            if (right)
                return FrameHit.Right;
        }

        return titleBar is { Visible: true } && titleBar.Bounds.Contains(point) ? FrameHit.Caption : FrameHit.Client;
    }

    protected override void OnResize(EventArgs e)
    {
        base.OnResize(e);
        UpdateFrameLayout();
    }

    protected override void OnDpiChanged(DpiChangedEventArgs e)
    {
        base.OnDpiChanged(e);
        UpdateFrameLayout();
    }

    private void UpdateFrameLayout()
    {
        var resizable = beforeFullscreen is null && WindowState == FormWindowState.Normal;
        Padding = resizable ? new Padding(LogicalToDeviceUnits(6)) : Padding.Empty;
        titleBar?.SetMaximized(WindowState == FormWindowState.Maximized);
    }

    protected override bool ProcessCmdKey(ref Message message, Keys keys) =>
        HandlePlayerShortcut(keys) || base.ProcessCmdKey(ref message, keys);

    private bool HandlePlayerShortcut(Keys keys)
    {
        if (openingPlayer)
            return false;
        if (keys == (Keys.Control | Keys.L))
            BeginInvoke(new Action(async () => await SelectServerAsync()));
        else if (keys == (Keys.Control | Keys.R) && playerUrl is not null)
            BeginInvoke(new Action(async () => await OpenPlayerAsync()));
        else
            return false;
        return true;
    }

    protected override async void OnShown(EventArgs e)
    {
        base.OnShown(e);
        if (playerUrl is null || configureOnStart)
        {
            await SelectServerAsync(openCurrentOnCancel: true);
            return;
        }

        await OpenPlayerAsync();
    }

    protected override void Dispose(bool disposing)
    {
        base.Dispose(disposing);
        if (disposing)
            productIcon?.Dispose();
    }

    private async Task SelectServerAsync(bool openCurrentOnCancel = false)
    {
        var selected = Program.PromptForServer(this, playerUrl);
        if (selected is null && !openCurrentOnCancel)
            return;

        if (selected is not null)
        {
            try
            {
                Program.SaveServer(settingsPath, selected);
                playerUrl = selected;
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            {
                MessageBox.Show(this, error.Message, "VOLT", MessageBoxButtons.OK, MessageBoxIcon.Error);
                return;
            }
        }

        if (playerUrl is not null)
            await OpenPlayerAsync();
    }

    private async Task OpenPlayerAsync()
    {
        if (playerUrl is null || openingPlayer)
            return;

        openingPlayer = true;
        chooseServer.Enabled = false;
        openPlayer.Enabled = false;
        ShowStatus("Opening VOLT…");
        try
        {
            if (replaceBrowserOnRetry)
            {
                var browserIndex = Controls.GetChildIndex(browser);
                Controls.Remove(browser);
                browser.Dispose();
                browser = CreateBrowser();
                browser.KeyDown += BrowserKeyDown;
                browser.DefaultBackgroundColor = BackColor;
                Controls.Add(browser);
                Controls.SetChildIndex(browser, browserIndex);
                replaceBrowserOnRetry = false;
            }

            var view = browser.CoreWebView2;
            if (view is null)
            {
                // Playback starts after the player prepares its stream, too late to count as
                // a click, so the default policy blocks it.
                var environment = await CoreWebView2Environment.CreateAsync(
                    userDataFolder: Path.Combine(dataDirectory, "WebView2"),
                    options: new CoreWebView2EnvironmentOptions("--autoplay-policy=no-user-gesture-required"));
                if (IsDisposed)
                    return;

                await browser.EnsureCoreWebView2Async(environment);
                if (IsDisposed)
                    return;

                view = browser.CoreWebView2 ?? throw new InvalidOperationException("WebView2 did not initialize.");
                ConfigureBrowser(view);
            }

            view.Navigate(playerUrl.AbsoluteUri);
        }
        catch (WebView2RuntimeNotFoundException)
        {
            ShowStatus("Install the Microsoft Edge WebView2 Runtime, then choose Retry.");
        }
        catch (Exception error) when (error is COMException or InvalidOperationException or IOException or UnauthorizedAccessException)
        {
            ShowStatus($"VOLT could not open the embedded player.\nChoose Retry to reconnect.\n\n{error.Message}");
        }
        finally
        {
            openingPlayer = false;
            if (!IsDisposed)
            {
                chooseServer.Enabled = true;
                openPlayer.Enabled = true;
            }
        }
    }

    private static WebView2 CreateBrowser() => new() { Dock = DockStyle.Fill, Visible = false };

    private void BrowserKeyDown(object? sender, KeyEventArgs key)
    {
        if (HandlePlayerShortcut(key.KeyData))
            key.SuppressKeyPress = true;
    }

    private void ConfigureBrowser(CoreWebView2 view)
    {
        var control = browser;
        view.Settings.AreHostObjectsAllowed = false;
        view.Settings.IsWebMessageEnabled = false;
        view.Settings.AreDevToolsEnabled = false;
        // The window only ever shows the VOLT server. Anything else opens in the
        // system browser, where the address bar shows where the user really is.
        view.NavigationStarting += (_, navigation) =>
        {
            if (control == browser && !replaceBrowserOnRetry
                && Uri.TryCreate(navigation.Uri, UriKind.Absolute, out var target)
                && target.Scheme is "http" or "https")
            {
                if (IsServerOrigin(target))
                {
                    activeNavigation = navigation.NavigationId;
                    return;
                }
                navigation.Cancel = true;
                if (navigation.IsUserInitiated)
                    OpenInSystemBrowser(target);
                return;
            }

            navigation.Cancel = true;
        };
        view.NavigationCompleted += (_, navigation) =>
        {
            if (control != browser || replaceBrowserOnRetry || navigation.NavigationId != activeNavigation)
                return;

            if (navigation.IsSuccess && navigation.HttpStatusCode < 400)
            {
                statusPanel.Hide();
                browser.Show();
            }
            else if (navigation.WebErrorStatus != CoreWebView2WebErrorStatus.OperationCanceled)
            {
                var reason = navigation.HttpStatusCode >= 400
                    ? $"HTTP {navigation.HttpStatusCode}"
                    : navigation.WebErrorStatus.ToString();
                ShowStatus($"VOLT could not load the page ({reason}).\nChoose Retry or change servers.");
            }
        };
        view.NewWindowRequested += (_, request) =>
        {
            request.Handled = true;
            if (control != browser || replaceBrowserOnRetry || !request.IsUserInitiated
                || !Uri.TryCreate(request.Uri, UriKind.Absolute, out var target)
                || target.Scheme is not ("http" or "https") || target.Host.Length == 0
                || target.UserInfo.Length > 0)
            {
                return;
            }

            if (playerUrl is not null && Uri.Compare(playerUrl, target, UriComponents.SchemeAndServer,
                    UriFormat.SafeUnescaped, StringComparison.OrdinalIgnoreCase) == 0)
            {
                view.Navigate(target.AbsoluteUri);
                return;
            }

            try
            {
                using var process = Process.Start(new ProcessStartInfo(target.AbsoluteUri) { UseShellExecute = true });
            }
            catch (Exception error) when (error is Win32Exception or InvalidOperationException or UnauthorizedAccessException)
            {
                BeginInvoke(new Action(() =>
                {
                    if (!IsDisposed)
                        MessageBox.Show(this, "VOLT could not open the link in your default browser.", "VOLT",
                            MessageBoxButtons.OK, MessageBoxIcon.Warning);
                }));
            }
        };
        view.ContainsFullScreenElementChanged += (_, _) =>
        {
            if (control == browser && !replaceBrowserOnRetry)
                SetFullscreen(view.ContainsFullScreenElement);
        };
        view.ProcessFailed += (_, failure) =>
        {
            if (control != browser || replaceBrowserOnRetry || failure.ProcessFailedKind is not
                (CoreWebView2ProcessFailedKind.BrowserProcessExited or CoreWebView2ProcessFailedKind.RenderProcessExited))
            {
                return;
            }

            replaceBrowserOnRetry = true;
            SetFullscreen(false);
            ShowStatus("The embedded player closed unexpectedly.\nChoose Retry to reconnect.");
        };
    }

    private bool IsServerOrigin(Uri target) =>
        playerUrl is not null
        && string.Equals(target.Scheme, playerUrl.Scheme, StringComparison.OrdinalIgnoreCase)
        && string.Equals(target.IdnHost, playerUrl.IdnHost, StringComparison.OrdinalIgnoreCase)
        && target.Port == playerUrl.Port;

    private static void OpenInSystemBrowser(Uri target)
    {
        try
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(target.AbsoluteUri)
            {
                UseShellExecute = true,
            });
        }
        catch (System.ComponentModel.Win32Exception)
        {
            // No default browser is registered; leave the player where it is.
        }
    }

    private void ShowStatus(string message)
    {
        if (IsDisposed)
            return;

        statusMessage.Text = message;
        browser.Hide();
        statusPanel.Show();
        openPlayer.Enabled = playerUrl is not null && !openingPlayer;
    }

    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        ApplyWindowColors();
    }

    protected override void OnSystemColorsChanged(EventArgs e)
    {
        base.OnSystemColorsChanged(e);
        if (IsHandleCreated)
            ApplyWindowColors();
    }

    private void ApplyWindowColors()
    {
        BackColor = VoltLook.Ink;
        statusMessage.ForeColor = VoltLook.Paper;
        if (!replaceBrowserOnRetry)
            browser.DefaultBackgroundColor = VoltLook.Ink;
        VoltLook.ApplyFrame(this);
    }

    private void SetFullscreen(bool fullscreen)
    {
        if (fullscreen && beforeFullscreen is null)
        {
            beforeFullscreen = WindowState;
            titleBar.Hide();
            if (WindowState == FormWindowState.Maximized)
                WindowState = FormWindowState.Normal;
            WindowState = FormWindowState.Maximized;
        }
        else if (!fullscreen && beforeFullscreen is { } previousState)
        {
            beforeFullscreen = null;
            WindowState = FormWindowState.Normal;
            titleBar.Show();
            WindowState = previousState;
        }
    }
}
