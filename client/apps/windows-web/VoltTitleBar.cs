using System.Drawing.Drawing2D;

namespace Volt.Windows;

internal sealed class VoltTitleBar : Panel
{
    private readonly Button maximizeButton;
    private readonly Image mark;
    private readonly ToolTip tips = new();

    public VoltTitleBar(Action minimize, Action maximize, Action close)
    {
        using var source = typeof(VoltTitleBar).Assembly.GetManifestResourceStream("Volt.Mark.png")!;
        using var image = Image.FromStream(source);
        mark = new Bitmap(image);
        DoubleBuffered = true;
        Dock = DockStyle.Top;
        Height = 36;
        AccessibleName = "Volt window controls";
        AccessibleRole = AccessibleRole.TitleBar;

        var minimizeButton = CreateButton("Minimize", minimize);
        maximizeButton = CreateButton("Maximize", maximize);
        var closeButton = CreateButton("Close", close);
        Controls.Add(minimizeButton);
        Controls.Add(maximizeButton);
        Controls.Add(closeButton);
    }

    private Button CreateButton(string name, Action action)
    {
        var button = new FrameButton { AccessibleName = name, Dock = DockStyle.Right, Width = 42 };
        tips.SetToolTip(button, name);
        button.Click += (_, _) => action();
        return button;
    }

    public void SetMaximized(bool maximized)
    {
        var name = maximized ? "Restore" : "Maximize";
        maximizeButton.AccessibleName = name;
        tips.SetToolTip(maximizeButton, name);
        maximizeButton.Invalidate();
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        var size = LogicalToDeviceUnits(24);
        e.Graphics.InterpolationMode = InterpolationMode.HighQualityBicubic;
        e.Graphics.DrawImage(mark, LogicalToDeviceUnits(12), (Height - size) / 2, size, size);
    }

    protected override void WndProc(ref Message message)
    {
        if (message.Msg == 0x0084) // Let the form hit-test the empty drag region.
        {
            message.Result = -1; // HTTRANSPARENT
            return;
        }
        base.WndProc(ref message);
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) { tips.Dispose(); mark.Dispose(); }
        base.Dispose(disposing);
    }

    private sealed class FrameButton : Button
    {
        public FrameButton()
        {
            FlatStyle = FlatStyle.Flat;
            FlatAppearance.BorderSize = 0;
            UseVisualStyleBackColor = false;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            var hovered = ClientRectangle.Contains(PointToClient(MousePosition));
            var focused = Focused && ShowFocusCues;
            var contrast = SystemInformation.HighContrast;
            g.Clear(Parent?.BackColor ?? BackColor);
            var scale = DeviceDpi / 96f;
            g.TranslateTransform(Width / 2f, Height / 2f);
            g.ScaleTransform(scale, scale);
            g.SmoothingMode = SmoothingMode.AntiAlias;
            if (hovered || focused)
            {
                var fill = contrast ? SystemColors.Highlight : AccessibleName == "Close"
                    ? Color.FromArgb(117, 53, 61) : Color.FromArgb(40, 52, 58);
                using var brush = new SolidBrush(fill);
                g.FillEllipse(brush, -13, -13, 26, 26);
            }
            var ink = contrast ? (hovered || focused ? SystemColors.HighlightText : SystemColors.WindowText)
                : hovered || focused ? Color.White : Color.FromArgb(184, 192, 198);
            using var pen = new Pen(ink, 1.45f) { StartCap = LineCap.Round, EndCap = LineCap.Round };
            switch (AccessibleName)
            {
                case "Minimize":
                    g.DrawLine(pen, -5, 2, 5, 2);
                    break;
                case "Maximize":
                    g.DrawLines(pen, new PointF[] { new(-5, 1), new(-5, 5), new(-1, 5) });
                    g.DrawLines(pen, new PointF[] { new(1, -5), new(5, -5), new(5, -1) });
                    break;
                case "Restore":
                    g.DrawLines(pen, new PointF[] { new(-6, 2), new(-2, 2), new(-2, 6) });
                    g.DrawLines(pen, new PointF[] { new(2, -6), new(2, -2), new(6, -2) });
                    break;
                case "Close":
                    g.DrawLine(pen, -4, -4, 4, 4);
                    g.DrawLine(pen, -4, 4, 4, -4);
                    break;
            }
        }
    }
}
