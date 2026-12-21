package io.github.maftuuh1922.agenthome;

import android.animation.ValueAnimator;
import android.app.Activity;
import android.app.role.RoleManager;
import android.content.ActivityNotFoundException;
import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.content.res.Configuration;
import android.content.res.ColorStateList;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RadialGradient;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.os.Build;
import android.os.Bundle;
import android.provider.Settings;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextClock;
import android.widget.TextView;
import android.widget.Toast;

import java.text.Collator;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/** User-selected HOME activity. Android owns permissions, package lifecycle and default-app choice. */
public final class MainActivity extends Activity {
    private static final int BACK = 0xff091218, PANEL = 0xe9182730, STROKE = 0xff2d4650;
    private static final int WHITE = 0xfff4f7f4, SOFT = 0xffb3c8c9, MINT = 0xffa7e8d6;
    private static final int GOLD = 0xffffd689, QUIET = 0xff72949b;
    private static final String[] BROWSER = {"com.android.chrome", "org.chromium.webview_shell", "com.android.browser",
        "org.mozilla.firefox", "com.brave.browser"};
    private static final String[] CAMERA = {"com.android.camera2", "com.google.android.GoogleCamera", "org.lineageos.aperture"};
    private static final String[] FILES = {"com.google.android.documentsui", "com.android.documentsui", "com.google.android.apps.nbu.files"};
    private static final String[] SETTINGS = {"com.android.settings"};
    private static final String[] STORE = {"com.android.vending" };
    private static final String[] PHONE = {"com.android.dialer", "com.google.android.dialer" };
    private static final String[] MESSAGES = {"com.android.messaging", "com.google.android.apps.messaging"};
    private static final String[] CLOCK = {"com.android.deskclock", "com.google.android.deskclock"};
    private static final String[] CALCULATOR = {"com.android.calculator2", "com.google.android.calculator"};
    private static final String[] GALLERY = {"com.android.gallery3d", "com.google.android.apps.photos"};
    private static final String[] CONTACTS = {"com.android.contacts", "com.google.android.contacts"};
    private final ArrayList<App> apps = new ArrayList<>();
    private boolean drawer = false;
    private boolean started;
    private EditText search;
    private LinearLayout results;
    private TextView resultCount;
    private FrameLayout root;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
        getWindow().setStatusBarColor(Color.TRANSPARENT);
        getWindow().setNavigationBarColor(BACK);
        getWindow().setNavigationBarContrastEnforced(true);
        if (Build.VERSION.SDK_INT >= 30) getWindow().setDecorFitsSystemWindows(false);
        else getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::backToHome);
        }
        drawer = state != null && state.getBoolean("drawer");
        refreshApps();
        show(drawer, false);
        if (drawer && state != null && search != null) search.setText(state.getString("filter", ""));
        started = true;
    }

    @Override protected void onResume() {
        super.onResume();
        if (!started) return;
        refreshApps();
        if (drawer && search != null) renderResults(search.getText().toString());
        else show(false, false);
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putBoolean("drawer", drawer);
        if (search != null) out.putString("filter", search.getText().toString());
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (Intent.ACTION_MAIN.equals(intent.getAction()) && intent.hasCategory(Intent.CATEGORY_HOME)) show(false, false);
    }

    @Override public void onBackPressed() {
        backToHome();
    }

    private void backToHome() {
        if (drawer) show(false, true);
        // On HOME, no other task should be exposed by Back.
    }

    private void refreshApps() {
        PackageManager pm = getPackageManager();
        Intent all = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
        Map<ComponentName, App> entries = new LinkedHashMap<>();
        for (ResolveInfo ri : pm.queryIntentActivities(all, 0)) {
            if (ri.activityInfo == null || !ri.activityInfo.exported || getPackageName().equals(ri.activityInfo.packageName)) continue;
            ComponentName c = new ComponentName(ri.activityInfo.packageName, ri.activityInfo.name);
            if (entries.containsKey(c)) continue;
            CharSequence raw = ri.loadLabel(pm);
            String label = raw == null ? c.getPackageName() : raw.toString().trim();
            if (label.isEmpty()) label = c.getPackageName();
            entries.put(c, new App(c, label, ri, iconCode(c.getPackageName())));
        }
        apps.clear();
        apps.addAll(entries.values());
        Collator sort = Collator.getInstance();
        apps.sort((a, b) -> sort.compare(a.label, b.label));
    }

    private void launch(App app) {
        try {
            Intent open = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
                .setComponent(app.component).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED);
            startActivity(open);
        } catch (ActivityNotFoundException | SecurityException e) {
            Toast.makeText(this, "App is no longer available.", Toast.LENGTH_SHORT).show();
            refreshApps();
            if (drawer && search != null) renderResults(search.getText().toString());
            else show(false, false);
        }
    }

    private void selectHome() {
        RoleManager rm = getSystemService(RoleManager.class);
        try {
            if (rm != null && rm.isRoleAvailable(RoleManager.ROLE_HOME) && !rm.isRoleHeld(RoleManager.ROLE_HOME)) {
                startActivityForResult(rm.createRequestRoleIntent(RoleManager.ROLE_HOME), 12);
            } else {
                startActivity(new Intent(Settings.ACTION_HOME_SETTINGS));
            }
        } catch (ActivityNotFoundException | SecurityException e) {
            Toast.makeText(this, "Choose a Home app from Android Settings → Default apps.", Toast.LENGTH_LONG).show();
        }
    }

    private void show(boolean openDrawer, boolean animate) {
        if (!openDrawer && search != null) {
            InputMethodManager ime = getSystemService(InputMethodManager.class);
            if (ime != null) ime.hideSoftInputFromWindow(search.getWindowToken(), 0);
        }
        drawer = openDrawer;
        root = new FrameLayout(this);
        root.setBackgroundColor(BACK);
        root.addView(new Wallpaper(this, openDrawer), new FrameLayout.LayoutParams(-1, -1));
        LinearLayout body = column();
        root.addView(body, new FrameLayout.LayoutParams(-1, -1, Gravity.TOP | Gravity.CENTER_HORIZONTAL));
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            int left, top, right, bottom;
            if (Build.VERSION.SDK_INT >= 30) {
                Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                left = bars.left; top = bars.top; right = bars.right; bottom = bars.bottom;
            } else {
                left = insets.getSystemWindowInsetLeft(); top = insets.getSystemWindowInsetTop();
                right = insets.getSystemWindowInsetRight(); bottom = insets.getSystemWindowInsetBottom();
            }
            int pad = dp(getResources().getConfiguration().screenWidthDp >= 600 ? 38 : 22);
            body.setPadding(left + pad, top + dp(14), right + pad, bottom + dp(12));
            return insets;
        });
        getWindow().setNavigationBarColor(openDrawer ? 0xff0f1d25 : BACK);
        if (openDrawer) drawer(body); else home(body);
        setContentView(root);
        root.requestApplyInsets();
        if (animate && ValueAnimator.areAnimatorsEnabled()) {
            body.setAlpha(0.72f);
            body.setTranslationY(dp(5));
            body.animate().alpha(1f).translationY(0f).setDuration(170).start();
        }
    }

    private void home(LinearLayout body) {
        search = null;
        results = null;
        resultCount = null;
        header(body, false);
        boolean compact = getResources().getConfiguration().orientation == Configuration.ORIENTATION_LANDSCAPE;
        LinearLayout hero = column();
        textBlock(hero, "GUEST WORKSPACE", 10, MINT, 0.20f, true);
        TextClock time = clock(compact ? 42 : 65, WHITE, "h:mm", "HH:mm");
        time.setFontFeatureSettings("tnum");
        time.setLetterSpacing(-0.06f);
        hero.addView(time, new LinearLayout.LayoutParams(-2, -2));
        TextClock date = clock(15, SOFT, "EEEE, MMMM d", "EEEE, MMMM d");
        date.setLetterSpacing(0.005f);
        hero.addView(date, new LinearLayout.LayoutParams(-2, -2));
        LinearLayout.LayoutParams heroParams = new LinearLayout.LayoutParams(-1, compact ? 0 : -2, compact ? 1 : 0);
        heroParams.topMargin = dp(compact ? 8 : 27);
        body.addView(hero, heroParams);
        if (!compact) body.addView(new View(this), new LinearLayout.LayoutParams(1, 0, 1));

        TextView open = text("All apps  ↗", 14, WHITE, 0.025f, true);
        open.setContentDescription("All apps");
        open.setGravity(Gravity.CENTER);
        open.setMinHeight(dp(48));
        open.setPadding(dp(18), 0, dp(18), 0);
        open.setBackground(touch(PANEL, STROKE, 24));
        action(open, v -> show(true, true));
        LinearLayout.LayoutParams openParams = new LinearLayout.LayoutParams(-2, -2);
        openParams.gravity = Gravity.CENTER_HORIZONTAL;
        openParams.bottomMargin = dp(compact ? 7 : 13);
        body.addView(open, openParams);

        LinearLayout dock = new LinearLayout(this);
        dock.setGravity(Gravity.CENTER);
        dock.setOrientation(LinearLayout.HORIZONTAL);
        dock.setPadding(dp(4), dp(compact ? 4 : 8), dp(4), dp(compact ? 5 : 8));
        dock.setBackground(round(PANEL, STROKE, 26));
        ArrayList<App> picks = new ArrayList<>();
        for (String[] category : Arrays.asList(BROWSER, FILES, CAMERA, SETTINGS)) {
            App pick = firstOf(category);
            if (pick != null && !picks.contains(pick)) picks.add(pick);
        }
        for (String[] category : Arrays.asList(STORE, CLOCK, CALCULATOR, MESSAGES, PHONE)) {
            App pick = firstOf(category);
            if (picks.size() < 4 && pick != null && !picks.contains(pick)) picks.add(pick);
        }
        for (App a : apps) if (picks.size() < 4 && !picks.contains(a)) picks.add(a);
        for (App a : picks) dock.addView(tile(a, compact ? 38 : 47), new LinearLayout.LayoutParams(0, -2, 1));
        if (picks.isEmpty()) {
            TextView empty = text("Installed apps appear here", 13, SOFT, 0, false);
            empty.setPadding(dp(12), dp(12), dp(12), dp(12));
            dock.addView(empty);
        }
        LinearLayout.LayoutParams dockParams = new LinearLayout.LayoutParams(-1, -2);
        body.addView(dock, dockParams);
    }

    private void header(LinearLayout body, boolean all) {
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setOrientation(LinearLayout.HORIZONTAL);
        if (!all) {
            ImageView mark = new ImageView(this);
            mark.setImageResource(R.drawable.launcher);
            mark.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            LinearLayout.LayoutParams markParams = new LinearLayout.LayoutParams(dp(34), dp(34));
            markParams.setMarginEnd(dp(9));
            row.addView(mark, markParams);
            LinearLayout label = column();
            textBlock(label, "ANDROID AGENT", 12, WHITE, 0.09f, true);
            textBlock(label, "FOR LINUX", 9, MINT, 0.15f, true);
            row.addView(label, new LinearLayout.LayoutParams(0, -2, 1));
        } else {
            LinearLayout label = column();
            textBlock(label, "GUEST WORKSPACE", 10, MINT, 0.16f, true);
            textBlock(label, "All apps", 28, WHITE, -0.025f, true);
            row.addView(label, new LinearLayout.LayoutParams(0, -2, 1));
        }
        TextView role = text(all ? "← Home" : "Home options", 12, SOFT, 0.02f, true);
        role.setContentDescription(all ? "Back to Home" : "Home options");
        role.setGravity(Gravity.CENTER);
        role.setPadding(dp(11), 0, dp(11), 0);
        role.setMinHeight(dp(48));
        role.setBackground(touch(0x59263a43, STROKE, 18));
        action(role, v -> { if (all) show(false, true); else selectHome(); });
        row.addView(role, new LinearLayout.LayoutParams(-2, -2));
        body.addView(row, new LinearLayout.LayoutParams(-1, -2));
    }

    private void drawer(LinearLayout body) {
        body.setFocusableInTouchMode(true);
        body.requestFocus();
        header(body, true);
        search = new EditText(this);
        search.setSingleLine(true);
        search.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        search.setHint("Search apps");
        search.setContentDescription("Search apps");
        search.setTextColor(WHITE);
        search.setHintTextColor(SOFT);
        search.setTextSize(15);
        search.setBackground(round(PANEL, STROKE, 18));
        search.setPadding(dp(15), 0, dp(15), 0);
        LinearLayout.LayoutParams field = new LinearLayout.LayoutParams(-1, dp(51));
        field.topMargin = dp(12);
        body.addView(search, field);
        resultCount = text("", 11, MINT, 0.10f, true);
        resultCount.setPadding(dp(2), dp(14), 0, dp(7));
        body.addView(resultCount, new LinearLayout.LayoutParams(-1, -2));
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(false);
        scroll.setClipToPadding(false);
        scroll.setPadding(0, 0, 0, dp(6));
        results = column();
        scroll.addView(results, new ScrollView.LayoutParams(-1, -2));
        body.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        search.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int st, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int st, int before, int count) {
                renderResults(s.toString()); scroll.scrollTo(0, 0);
            }
            @Override public void afterTextChanged(Editable e) {}
        });
        body.requestFocus();
        renderResults("");
    }

    private void renderResults(String query) {
        results.removeAllViews();
        String q = query.trim().toLowerCase(Locale.ROOT);
        List<App> found = new ArrayList<>();
        for (App a : apps) if (a.label.toLowerCase(Locale.ROOT).contains(q) || a.component.getPackageName().contains(q)) found.add(a);
        resultCount.setText(found.size() + (found.size() == 1 ? "  APP" : "  APPS"));
        if (found.isEmpty()) {
            TextView empty = text("No matching apps", 16, SOFT, 0, true);
            empty.setGravity(Gravity.CENTER);
            empty.setPadding(0, dp(28), 0, dp(20));
            results.addView(empty);
            return;
        }
        int width = getResources().getConfiguration().screenWidthDp;
        int cols = width >= 720 ? 7 : width >= 590 ? 6 : width >= 430 ? 5 : width >= 340 ? 4 : 3;
        for (int i = 0; i < found.size(); i += cols) {
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.TOP);
            for (int j = 0; j < cols; j++) {
                View cell = i + j < found.size() ? tile(found.get(i + j), 48) : new View(this);
                row.addView(cell, new LinearLayout.LayoutParams(0, -2, 1));
            }
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-1, -2);
            lp.bottomMargin = dp(6);
            results.addView(row, lp);
        }
    }

    private View tile(App app, int iconDp) {
        LinearLayout v = column();
        v.setGravity(Gravity.CENTER_HORIZONTAL);
        v.setPadding(dp(2), dp(4), dp(2), dp(3));
        v.setBackground(touch(Color.TRANSPARENT, Color.TRANSPARENT, 15));
        v.setContentDescription("Open " + app.label);
        v.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
        action(v, w -> launch(app));
        if (app.icon != 0) {
            View symbol = new AppArt(this, app.icon);
            symbol.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            v.addView(symbol, new LinearLayout.LayoutParams(dp(iconDp), dp(iconDp)));
        } else {
            FrameLayout bg = new FrameLayout(this);
            bg.setBackground(round(0xff263b44, 0xff3b5560, 15));
            bg.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
            ImageView img = new ImageView(this);
            Drawable icon;
            try { icon = app.info.loadIcon(getPackageManager()); }
            catch (RuntimeException e) { icon = getPackageManager().getDefaultActivityIcon(); }
            img.setImageDrawable(icon);
            img.setScaleType(ImageView.ScaleType.FIT_CENTER);
            bg.addView(img, new FrameLayout.LayoutParams(dp(iconDp - 9), dp(iconDp - 9), Gravity.CENTER));
            v.addView(bg, new LinearLayout.LayoutParams(dp(iconDp), dp(iconDp)));
        }
        TextView subtitle = text(app.label, 11, WHITE, 0, false);
        subtitle.setGravity(Gravity.CENTER);
        subtitle.setMaxLines(1);
        subtitle.setEllipsize(TextUtils.TruncateAt.END);
        subtitle.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        LinearLayout.LayoutParams subParams = new LinearLayout.LayoutParams(-1, -2);
        subParams.topMargin = dp(5);
        v.addView(subtitle, subParams);
        return v;
    }

    private App firstOf(String[] group) {
        for (String p : group) for (App a : apps) if (p.equals(a.component.getPackageName())) return a;
        return null;
    }

    private static int iconCode(String p) {
        List<String[]> sets = Arrays.asList(BROWSER, FILES, CAMERA, SETTINGS, STORE, PHONE, MESSAGES, CLOCK, CALCULATOR, GALLERY, CONTACTS);
        for (int i = 0; i < sets.size(); i++) for (String name : sets.get(i)) if (name.equals(p)) return i + 1;
        return 0;
    }

    private static final class App {
        final ComponentName component;
        final String label;
        final ResolveInfo info;
        final int icon;
        App(ComponentName c, String label, ResolveInfo info, int icon) { component = c; this.label = label; this.info = info; this.icon = icon; }
    }

    private LinearLayout column() {
        LinearLayout v = new LinearLayout(this);
        v.setOrientation(LinearLayout.VERTICAL);
        return v;
    }

    private TextView text(String s, int sp, int color, float spacing, boolean emph) {
        TextView v = new TextView(this);
        v.setText(s); v.setTextSize(sp); v.setTextColor(color); v.setLetterSpacing(spacing);
        v.setIncludeFontPadding(false);
        if (emph) v.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        return v;
    }

    private void textBlock(LinearLayout col, String s, int sp, int color, float spacing, boolean emph) {
        col.addView(text(s, sp, color, spacing, emph), new LinearLayout.LayoutParams(-2, -2));
    }

    private TextClock clock(int sp, int color, String fmt12, String fmt24) {
        TextClock c = new TextClock(this);
        c.setFormat12Hour(fmt12); c.setFormat24Hour(fmt24); c.setTextSize(sp); c.setTextColor(color);
        c.setIncludeFontPadding(false);
        c.setTypeface(Typeface.create(sp >= 40 ? "sans-serif-light" : "sans-serif", Typeface.NORMAL));
        return c;
    }

    private void action(View v, View.OnClickListener onClick) { v.setFocusable(true); v.setOnClickListener(onClick); }
    private int dp(float dp) { return Math.round(dp * getResources().getDisplayMetrics().density); }

    private Drawable round(int fill, int border, float radius) {
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(fill);
        bg.setCornerRadius(dp(radius));
        if (border != Color.TRANSPARENT) bg.setStroke(dp(1), border);
        return bg;
    }

    private Drawable touch(int fill, int border, float radius) {
        return new RippleDrawable(ColorStateList.valueOf(0x45a7e8d6), round(fill, border, radius), round(Color.WHITE, Color.TRANSPARENT, radius));
    }

    /** Scalable, original blueprint artwork; no bitmaps, textures or downloads. */
    private static final class Wallpaper extends View {
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF oval = new RectF();
        private final boolean dim;
        Wallpaper(Activity host, boolean dim) {
            super(host); this.dim = dim;
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        }
        @Override protected void onDraw(Canvas c) {
            super.onDraw(c);
            final float w = getWidth(), h = getHeight(), m = Math.min(w, h);
            if (m < 1) return;
            final float cx = w * (w > h ? 0.69f : 0.56f), cy = h * (w > h ? 0.49f : 0.53f);
            p.setStyle(Paint.Style.FILL);
            p.setShader(new LinearGradient(0, 0, w * .35f, h, new int[] {0xff111e26, 0xff0b1a23, BACK}, null, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, p);
            p.setShader(new RadialGradient(cx, cy, m * .59f,
                new int[]{ dim ? 0xff182b33 : 0xff26454a, 0x0024494b }, null, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, p);
            p.setShader(null);
            float step = m * .055f;
            p.setColor(dim ? 0x12597479 : 0x35597479);
            float r = Math.max(1f, m * .0018f);
            for (float x = step; x < w; x += step) for (float y = step; y < h; y += step) c.drawCircle(x, y, r, p);
            if (dim) return;
            c.save();
            c.translate(cx, cy);
            c.scale(m / 400f, m / 400f);
            c.rotate(-24f);
            p.setStyle(Paint.Style.STROKE);
            p.setStrokeWidth(1.25f);
            oval.set(-149, -96, 149, 96);
            p.setColor(0xff446674);
            c.drawOval(oval, p);
            oval.inset(17, 13);
            p.setColor(0xff58958e);
            c.drawArc(oval, 18, 310, false, p);
            oval.inset(15, 12);
            p.setColor(0xff3a6570);
            c.drawArc(oval, 172, 277, false, p);
            oval.set(-106, -65, 106, 65);
            p.setColor(0xff73aaa3);
            p.setStrokeWidth(2f);
            c.drawArc(oval, 196, 53, false, p);
            c.drawArc(oval, -11, 33, false, p);
            // Topographic outline of an unfolded relay beacon.
            Path path = new Path();
            path.moveTo(-66, 8); path.lineTo(-9, -35); path.lineTo(67, -7); path.lineTo(13, 37); path.close();
            p.setColor(0xff97d5c5);
            c.drawPath(path, p);
            p.setColor(0xff729d9b);
            c.drawLine(-9, -35, 13, 37, p);
            c.drawLine(-66, 8, 67, -7, p);
            c.drawLine(-52, 16, -52, 37, p);
            c.drawLine(-52, 37, 20, 62, p);
            c.drawLine(20, 62, 62, 28, p);
            c.drawLine(62, 28, 62, 0, p);
            p.setStyle(Paint.Style.FILL);
            p.setColor(GOLD);
            c.drawCircle(128, 0, 4.2f, p);
            p.setColor(0x4bffd689);
            c.drawCircle(128, 0, 8.3f, p);
            p.setColor(MINT);
            c.drawCircle(-97, -43, 3f, p);
            c.restore();

            p.setTextSize(m * 0.0218f);
            p.setTypeface(Typeface.create("monospace", Typeface.NORMAL));
            p.setColor(QUIET);
            c.drawText("01 / DEVICE INTERFACE", w * 0.076f, h * .725f, p);
        }
    }

    /** Original rounded icon family for common system apps, including Google image variants. */
    private static final class AppArt extends View {
        private static final int[] FILL = {BACK, 0xff294e59, 0xff55442e, 0xff453c59, 0xff304954,
            0xff2d5145, 0xff315445, 0xff534357, 0xff34465b, 0xff574631, 0xff4e3b5b, 0xff3b4e51};
        private static final int[] INK = {WHITE, 0xffb3eeeb, 0xffffdda3, 0xffe6d5ff, 0xffd6ebee,
            0xffb6eacc, 0xffafefd1, 0xfff5d3ed, 0xffcee3ff, 0xffffd999, 0xffecd4fc, 0xffd4f4ed};
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF rect = new RectF();
        private final Path path = new Path();
        private final int kind;
        AppArt(Activity a, int kind) { super(a); this.kind = kind; }
        private void box(Canvas c, float l, float t, float r, float b, float radius) {
            rect.set(l, t, r, b); c.drawRoundRect(rect, radius, radius, p);
        }
        private void mark(Canvas c, float... xy) {
            path.reset(); path.moveTo(xy[0], xy[1]);
            for (int i = 2; i < xy.length; i += 2) path.lineTo(xy[i], xy[i+1]);
            c.drawPath(path, p);
        }
        @Override protected void onDraw(Canvas c) {
            super.onDraw(c);
            c.save();
            c.scale(getWidth()/48f, getHeight()/48f);
            p.setStyle(Paint.Style.FILL); p.setColor(FILL[kind]); box(c, .5f,.5f,47.5f,47.5f,16);
            p.setStyle(Paint.Style.STROKE); p.setColor(0x38ffffff); p.setStrokeWidth(1);
            box(c, .8f,.8f,47.2f,47.2f,16);
            p.setColor(INK[kind]); p.setStrokeWidth(1.75f); p.setStrokeCap(Paint.Cap.ROUND); p.setStrokeJoin(Paint.Join.ROUND);
            switch (kind) {
                case 1: // Compass / browser
                    c.drawCircle(24,24,10.8f,p);
                    mark(c, 29.6f,18.3f,26.7f,26.5f,18.7f,29.3f,21.6f,21.4f,29.6f,18.3f);
                    c.drawLine(24,12.5f,24,15,p); c.drawLine(24,33,24,35.5f,p); break;
                case 2: // Folder
                    mark(c, 12,19,12,16,14,14,21,14,24,18,34,18,36,20,36,32,34,34,14,34,12,32,12,19);
                    c.drawLine(16,23,32,23,p); break;
                case 3: // Camera
                    box(c, 12,17,36,33,3); c.drawCircle(24,25.5f,5,p);
                    mark(c, 18,17,20,14,28,14,30,17); c.drawPoint(33,21,p); break;
                case 4: // Sliders
                    for (int i=0;i<3;i++) {
                        float y=16+8*i, x=i==1?29:20;
                        c.drawLine(13,y,x-2.6f,y,p); c.drawLine(x+2.6f,y,35,y,p); c.drawCircle(x,y,2.6f,p);
                    } break;
                case 5: // Store
                    box(c,14,18,34,34,3); rect.set(20,11,28,22); c.drawArc(rect,180,180,false,p);
                    mark(c, 22,23,27,26,22,29,22,23); break;
                case 6: // Phone
                    mark(c, 16,13,20,16,19,20,22,25,27,28,31,27,35,31,32,35,27,34,20,30,16,25,13,19,13,15,16,13); break;
                case 7: // Messaging
                    mark(c, 13,17,15,15,33,15,35,17,35,29,33,31,24,31,17,36,17,31,15,31,13,29,13,17);
                    c.drawCircle(19,23,.7f,p); c.drawCircle(24,23,.7f,p); c.drawCircle(29,23,.7f,p); break;
                case 8: // Clock
                    c.drawCircle(24,24,11,p); mark(c, 24,17,24,24,29,27); break;
                case 9: // Calculator
                    box(c,16,12,32,36,3); c.drawLine(20,19,28,19,p);
                    for(int x=21;x<=27;x+=6) for(int y=25;y<=31;y+=6) c.drawCircle(x,y,.8f,p); break;
                case 10: // Photos
                    box(c,12,15,36,34,3); c.drawCircle(20,21,2,p); mark(c, 15,30,21,25,26,29,31,24,34,28); break;
                case 11: // Contacts
                    c.drawCircle(24,18.5f,4.6f,p); rect.set(14,26,34,40); c.drawArc(rect,180,180,false,p); break;
            }
            c.restore();
        }
    }
}
