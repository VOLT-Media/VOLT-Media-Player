package app.volt.media;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
import android.graphics.drawable.LayerDrawable;
import android.graphics.drawable.StateListDrawable;
import android.widget.Button;
import android.widget.EditText;
import android.widget.TextView;

/** The buttons, fields and titles of the app's own screens, drawn like those of the player's pages. */
final class Look {
    /** The room around a button for its focus ring: the ring and the gap inside it. */
    static final int RING_DP = 6;
    private static Typeface titleFont;

    private Look() { }

    static int dp(Context context, float value) { return Math.round(value * context.getResources().getDisplayMetrics().density); }

    /** Cyan for the main action, quiet otherwise, and white with a ring while the remote is on it. */
    static Button button(Context context, String text, boolean primary) {
        Button button = new Button(context);
        button.setText(text);
        button.setAllCaps(false);
        button.setTextSize(15);
        button.setTypeface(Typeface.create("sans-serif-medium", primary ? Typeface.BOLD : Typeface.NORMAL));
        button.setStateListAnimator(null);
        int ink = context.getColor(R.color.ink), paper = context.getColor(R.color.paper), steel = context.getColor(R.color.steel);
        int cyan = context.getColor(R.color.cyan);
        int[] focused = {android.R.attr.state_focused}, pressed = {android.R.attr.state_pressed}, any = {};
        button.setTextColor(new ColorStateList(new int[][] {focused, any}, new int[] {ink, primary ? ink : paper}));
        StateListDrawable background = new StateListDrawable();
        background.addState(pressed, inset(context, pill(context, primary ? context.getColor(R.color.cyan_pressed) : steel, steel, primary ? 0 : 1)));
        background.addState(focused, new LayerDrawable(new Drawable[] {
                pill(context, 0, cyan, 3), inset(context, pill(context, paper, paper, 0))}));
        background.addState(any, inset(context, pill(context, primary ? cyan : context.getColor(R.color.graphite), steel, primary ? 0 : 1)));
        button.setBackground(background);
        button.setMinWidth(0);
        button.setMinimumWidth(0);
        button.setMinHeight(dp(context, 44 + 2 * RING_DP));
        button.setMinimumHeight(dp(context, 44 + 2 * RING_DP));
        int side = dp(context, 20 + RING_DP), top = dp(context, 8 + RING_DP);
        button.setPadding(side, top, side, top);
        return button;
    }

    static void field(EditText field) {
        Context context = field.getContext();
        StateListDrawable background = new StateListDrawable();
        background.addState(new int[] {android.R.attr.state_focused}, box(context, R.color.cyan, 2));
        background.addState(new int[] {}, box(context, R.color.steel, 1));
        field.setBackground(background);
        field.setTextSize(16);
        field.setTextColor(context.getColor(R.color.paper));
        field.setHintTextColor(context.getColor(R.color.fog));
        field.setMinHeight(dp(context, 48));
        int side = dp(context, 14), top = dp(context, 8);
        field.setPadding(side, top, side, top);
    }

    /** For the titles of screens only. Everything else uses the system's font. */
    static void title(TextView text, int size) {
        Context context = text.getContext();
        if (titleFont == null) titleFont = Typeface.createFromAsset(context.getAssets(), "Unbounded-ExtraBold.ttf");
        text.setTypeface(titleFont);
        text.setTextSize(size);
        text.setTextColor(context.getColor(R.color.paper));
    }

    private static GradientDrawable box(Context context, int line, int width) {
        GradientDrawable box = new GradientDrawable();
        box.setColor(context.getColor(R.color.ink));
        box.setCornerRadius(dp(context, 10));
        box.setStroke(dp(context, width), context.getColor(line));
        return box;
    }

    private static GradientDrawable pill(Context context, int fill, int line, int width) {
        GradientDrawable pill = new GradientDrawable();
        pill.setColor(fill);
        pill.setCornerRadius(dp(context, 200));
        if (width > 0) pill.setStroke(dp(context, width), line);
        return pill;
    }

    private static Drawable inset(Context context, Drawable inside) { return new InsetDrawable(inside, dp(context, RING_DP)); }
}
