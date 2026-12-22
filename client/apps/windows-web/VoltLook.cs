using System.Drawing.Drawing2D;
using System.Drawing.Text;
using System.Runtime.InteropServices;

namespace Volt.Windows;

/// <summary>
/// The colors, title font, buttons and fields of the app's own screens, drawn like those in
/// web-ui/src/controls.css. A Windows contrast theme replaces the colors.
/// </summary>
internal static class VoltLook
{
    private static bool Contrast => SystemInformation.HighContrast;
    internal static Color Ink => Contrast ? SystemColors.Window : Color.FromArgb(11, 12, 18);
    internal static Color Graphite => Contrast ? SystemColors.Window : Color.FromArgb(22, 24, 31);
    internal static Color Steel => Contrast ? SystemColors.WindowText : Color.FromArgb(42, 45, 56);
    internal static Color Fog => Contrast ? SystemColors.WindowText : Color.FromArgb(166, 170, 184);
    internal static Color Paper => Contrast ? SystemColors.WindowText : Color.FromArgb(244, 245, 240);
    internal static Color Cyan => Contrast ? SystemColors.Highlight : Color.FromArgb(95, 211, 208);
    internal static Color CyanHover => Contrast ? SystemColors.Highlight : Color.FromArgb(114, 193, 182);
    internal static Color Amber => Contrast ? SystemColors.WindowText : Color.FromArgb(255, 181, 71);
    internal static Color OnCyan => Contrast ? SystemColors.HighlightText : Color.FromArgb(11, 12, 18);

    private static readonly PrivateFontCollection titleFonts = LoadTitleFont();

    private static PrivateFontCollection LoadTitleFont()
    {
        using var source = typeof(VoltLook).Assembly.GetManifestResourceStream("Volt.Title.ttf")!;
        var bytes = new byte[source.Length];
        source.ReadExactly(bytes);
        // The collection reads this memory for as long as it lives, which is as long as the app.
        var memory = Marshal.AllocCoTaskMem(bytes.Length);
        Marshal.Copy(bytes, 0, memory, bytes.Length);
        var fonts = new PrivateFontCollection();
        fonts.AddMemoryFont(memory, bytes.Length);
        return fonts;
    }

    internal static Label Title(string text) => new()
    {
        Text = text,
        AutoSize = true,
        Font = new Font(titleFonts.Families[0], 17),
        ForeColor = Paper,
        // Only this way of drawing text knows fonts that are not installed.
        UseCompatibleTextRendering = true,
    };

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr window, int attribute, in int value, int size);

    internal static void ApplyFrame(Form form)
    {
        const int useImmersiveDarkMode = 20;
        if (!OperatingSystem.IsWindowsVersionAtLeast(10, 0, 19041))
            return;
        int dark = Contrast ? 0 : 1;
        DwmSetWindowAttribute(form.Handle, useImmersiveDarkMode, dark, sizeof(int));
    }

    internal static GraphicsPath Rounded(RectangleF area, float radius)
    {
        var size = Math.Min(radius * 2, Math.Min(area.Width, area.Height));
        var path = new GraphicsPath();
        path.AddArc(area.Left, area.Top, size, size, 180, 90);
        path.AddArc(area.Right - size, area.Top, size, size, 270, 90);
        path.AddArc(area.Right - size, area.Bottom - size, size, size, 0, 90);
        path.AddArc(area.Left, area.Bottom - size, size, size, 90, 90);
        path.CloseFigure();
        return path;
    }
}

/// <summary>A button: cyan for the main action, quiet otherwise.</summary>
internal sealed class PillButton : Button
{
    // Room around the button for the focus ring and the gap inside it.
    internal const int Ring = 6;
    private readonly bool primary;
    private bool hovered;
    private bool pressed;

    internal PillButton(string text, bool primary)
    {
        this.primary = primary;
        Text = text;
        AutoSize = true;
        Margin = Padding.Empty;
        FlatStyle = FlatStyle.Flat;
        FlatAppearance.BorderSize = 0;
        UseVisualStyleBackColor = false;
        Font = new Font("Segoe UI Semibold", 10);
    }

    public override Size GetPreferredSize(Size proposedSize)
    {
        var text = TextRenderer.MeasureText(Text, Font);
        return new Size(text.Width + LogicalToDeviceUnits(2 * (20 + Ring)),
            Math.Max(text.Height + LogicalToDeviceUnits(16), LogicalToDeviceUnits(44)) + LogicalToDeviceUnits(2 * Ring));
    }

    protected override void OnMouseEnter(EventArgs e) { hovered = true; base.OnMouseEnter(e); }
    protected override void OnMouseLeave(EventArgs e) { hovered = false; base.OnMouseLeave(e); }
    protected override void OnMouseDown(MouseEventArgs e) { pressed = true; base.OnMouseDown(e); }
    protected override void OnMouseUp(MouseEventArgs e) { pressed = false; base.OnMouseUp(e); }

    protected override void OnPaint(PaintEventArgs e)
    {
        var g = e.Graphics;
        var back = Parent?.BackColor ?? VoltLook.Ink;
        g.Clear(back);
        g.SmoothingMode = SmoothingMode.AntiAlias;
        float ring = LogicalToDeviceUnits(Ring), line = LogicalToDeviceUnits(1);
        var area = RectangleF.Inflate(ClientRectangle, -ring, -ring);

        var fill = primary ? (hovered ? VoltLook.CyanHover : VoltLook.Cyan)
            : hovered && !SystemInformation.HighContrast ? VoltLook.Steel : VoltLook.Graphite;
        var ink = primary ? VoltLook.OnCyan : VoltLook.Paper;
        if (!Enabled || pressed)
        {
            fill = Mix(fill, back);
            ink = !Enabled ? Mix(ink, back) : ink;
        }
        using (var path = VoltLook.Rounded(area, area.Height))
        using (var brush = new SolidBrush(fill))
            g.FillPath(brush, path);
        if (!primary)
        {
            using var path = VoltLook.Rounded(RectangleF.Inflate(area, -line / 2, -line / 2), area.Height);
            using var pen = new Pen(VoltLook.Steel, line);
            g.DrawPath(pen, path);
        }
        if (Focused && ShowFocusCues)
        {
            float width = LogicalToDeviceUnits(3);
            using var path = VoltLook.Rounded(RectangleF.Inflate(ClientRectangle, -width / 2 - 0.5f, -width / 2 - 0.5f), Height);
            using var pen = new Pen(VoltLook.Cyan, width);
            g.DrawPath(pen, path);
        }
        TextRenderer.DrawText(g, Text, Font, ClientRectangle, ink,
            TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | (ShowKeyboardCues ? 0 : TextFormatFlags.HidePrefix));
    }

    private static Color Mix(Color a, Color b) => Color.FromArgb((a.R + b.R) / 2, (a.G + b.G) / 2, (a.B + b.B) / 2);
}

/// <summary>A text box inside a rounded outline that turns cyan while typing.</summary>
internal sealed class RoundedField : Panel
{
    internal TextBox Box { get; } = new() { BorderStyle = BorderStyle.None, Font = new Font("Segoe UI", 11) };

    internal RoundedField()
    {
        DoubleBuffered = true;
        ResizeRedraw = true;
        Margin = Padding.Empty;
        Cursor = Cursors.IBeam;
        Box.BackColor = VoltLook.Ink;
        Box.ForeColor = VoltLook.Paper;
        Box.GotFocus += (_, _) => Invalidate();
        Box.LostFocus += (_, _) => Invalidate();
        Click += (_, _) => Box.Focus();
        Controls.Add(Box);
    }

    protected override void OnLayout(LayoutEventArgs e)
    {
        base.OnLayout(e);
        var side = LogicalToDeviceUnits(14);
        Box.SetBounds(side, (Height - Box.Height) / 2, Math.Max(0, Width - 2 * side), Box.Height);
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        float width = LogicalToDeviceUnits(Box.Focused ? 2 : 1);
        var area = RectangleF.Inflate(ClientRectangle, -width / 2 - 0.5f, -width / 2 - 0.5f);
        using var path = VoltLook.Rounded(area, LogicalToDeviceUnits(10));
        using var brush = new SolidBrush(VoltLook.Ink);
        using var pen = new Pen(Box.Focused ? VoltLook.Cyan : VoltLook.Steel, width);
        g.FillPath(brush, path);
        g.DrawPath(pen, path);
    }
}
