package com.anyprofile.home;

import android.accounts.AccountManager;
import android.accounts.OperationCanceledException;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.LauncherActivityInfo;
import android.content.pm.LauncherApps;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.os.SystemClock;
import android.os.UserHandle;
import android.provider.Settings;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.widget.AbsListView;
import android.widget.BaseAdapter;
import android.widget.GridView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.TextView;
import android.widget.Toast;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;

public class MainActivity extends Activity {

    private static final String PKG_PLAY_STORE = "com.android.vending";
    private static final String PKG_AURORA_STORE = "com.aurora.store";

    private static final String[][] DOCK_SLOTS = {
            {"com.android.chrome", "org.chromium.webview_shell"},
            {"com.android.documentsui", "com.google.android.documentsui"},
            {"com.android.gallery3d"},
            {"com.android.camera2"},
            {"com.android.settings"}
    };

    private static final Set<String> ALL_DOCK_PACKAGES = new HashSet<>();

    static {
        for (String[] slot : DOCK_SLOTS) {
            for (String pkg : slot) {
                ALL_DOCK_PACKAGES.add(pkg);
            }
        }
    }

    private static final int MENU_APP_INFO = 1;
    private static final int MENU_UNINSTALL = 2;

    private LauncherApps launcherApps;
    private GridView gridView;
    private LinearLayout dockContainer;
    private AppGridAdapter gridAdapter;
    private Handler mainHandler;
    private ExecutorService ioExecutor;
    private String lastLaunchPkg;
    private CharSequence lastLaunchLabel;
    private long lastLaunchAtMs;
    private String bouncePkg;
    private int bounceCount;
    private long lastBounceAtMs;
    private long lastRecoveryAtMs;

    private final Runnable reloadRunnable = this::reloadApps;

    private final LauncherApps.Callback appsCallback = new LauncherApps.Callback() {
        @Override
        public void onPackageRemoved(String packageName, UserHandle user) {
            scheduleReload();
        }

        @Override
        public void onPackageAdded(String packageName, UserHandle user) {
            scheduleReload();
        }

        @Override
        public void onPackageChanged(String packageName, UserHandle user) {
            scheduleReload();
        }

        @Override
        public void onPackagesAvailable(String[] packageNames, UserHandle user, boolean replacing) {
            scheduleReload();
        }

        @Override
        public void onPackagesUnavailable(String[] packageNames, UserHandle user, boolean replacing) {
            scheduleReload();
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().setDecorFitsSystemWindows(false);

        launcherApps = getSystemService(LauncherApps.class);
        mainHandler = new Handler(Looper.getMainLooper());
        ioExecutor = Executors.newSingleThreadExecutor();

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setLayoutParams(new ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT));

        gridView = new GridView(this);
        LinearLayout.LayoutParams gridParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f);
        gridView.setLayoutParams(gridParams);
        gridView.setStretchMode(GridView.STRETCH_COLUMN_WIDTH);
        gridView.setHorizontalSpacing(dp(8));
        gridView.setVerticalSpacing(dp(14));
        gridView.setPadding(dp(12), dp(16), dp(12), dp(12));
        gridView.setClipToPadding(false);
        gridView.setVerticalScrollBarEnabled(false);
        gridView.setSelector(android.R.color.transparent);

        gridAdapter = new AppGridAdapter();
        gridView.setAdapter(gridAdapter);

        dockContainer = new LinearLayout(this);
        dockContainer.setOrientation(LinearLayout.HORIZONTAL);
        dockContainer.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams dockParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT);
        dockParams.setMargins(dp(12), dp(6), dp(12), dp(10));
        dockContainer.setLayoutParams(dockParams);
        dockContainer.setPadding(dp(8), dp(8), dp(8), dp(8));

        GradientDrawable dockBg = new GradientDrawable();
        dockBg.setColor(0x33000000);
        dockBg.setCornerRadius(dp(26));
        dockContainer.setBackground(dockBg);

        root.addView(gridView);
        root.addView(dockContainer);

        root.setOnApplyWindowInsetsListener((v, insets) -> {
            Insets bars = insets.getInsets(
                    WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom);
            return WindowInsets.CONSUMED;
        });

        setContentView(root);
        updateGridColumns(getResources().getConfiguration());

        if (launcherApps != null) {
            launcherApps.registerCallback(appsCallback, mainHandler);
            reloadApps();
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (lastLaunchPkg != null) {
            String pkg = lastLaunchPkg;
            CharSequence label = lastLaunchLabel != null ? lastLaunchLabel : pkg;
            long elapsed = SystemClock.elapsedRealtime() - lastLaunchAtMs;
            lastLaunchPkg = null;
            lastLaunchLabel = null;
            // Immediate return to Home (<2.5s) indicates an interrupted update/split-install bounce.
            if (elapsed >= 0 && elapsed < 2500L) {
                long now = SystemClock.elapsedRealtime();
                if (pkg.equals(bouncePkg) && now - lastBounceAtMs < 15000L) {
                    bounceCount++;
                } else {
                    bouncePkg = pkg;
                    bounceCount = 1;
                }
                lastBounceAtMs = now;
                handleLaunchBounce(pkg, label, bounceCount);
            } else {
                bouncePkg = null;
                bounceCount = 0;
            }
        }
    }

    @Override
    public void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        updateGridColumns(newConfig);
    }

    @Override
    protected void onDestroy() {
        mainHandler.removeCallbacks(reloadRunnable);
        if (launcherApps != null) {
            launcherApps.unregisterCallback(appsCallback);
        }
        ioExecutor.shutdownNow();
        super.onDestroy();
    }

    @Override
    public void onBackPressed() {
        // Không thoát Home khi bấm Back
    }

    private void updateGridColumns(Configuration config) {
        boolean isLandscape = config.orientation == Configuration.ORIENTATION_LANDSCAPE;
        gridView.setNumColumns(isLandscape ? 6 : 4);
    }

    private void scheduleReload() {
        mainHandler.removeCallbacks(reloadRunnable);
        mainHandler.postDelayed(reloadRunnable, 150L);
    }

    private void reloadApps() {
        if (launcherApps == null || ioExecutor.isShutdown()) {
            return;
        }
        ioExecutor.execute(() -> {
            UserHandle myUser = Process.myUserHandle();
            List<LauncherActivityInfo> activities = launcherApps.getActivityList(null, myUser);
            PackageManager pm = getPackageManager();
            int iconDpi = getResources().getDisplayMetrics().densityDpi;
            String selfPkg = getPackageName();

            Map<String, LauncherActivityInfo> firstByPackage = new HashMap<>();
            for (LauncherActivityInfo info : activities) {
                String pkg = info.getComponentName().getPackageName();
                firstByPackage.putIfAbsent(pkg, info);
            }

            List<AppEntry> dockApps = new ArrayList<>(DOCK_SLOTS.length);
            for (String[] slotCandidates : DOCK_SLOTS) {
                for (String pkg : slotCandidates) {
                    LauncherActivityInfo info = firstByPackage.get(pkg);
                    if (info != null) {
                        dockApps.add(toEntry(info, pm, iconDpi));
                        break;
                    }
                }
            }

            List<AppEntry> gridApps = new ArrayList<>();
            LauncherActivityInfo playStore = firstByPackage.get(PKG_PLAY_STORE);
            if (playStore != null) {
                gridApps.add(toEntry(playStore, pm, iconDpi));
            }
            LauncherActivityInfo auroraStore = firstByPackage.get(PKG_AURORA_STORE);
            if (auroraStore != null) {
                gridApps.add(toEntry(auroraStore, pm, iconDpi));
            }

            List<AppEntry> userApps = new ArrayList<>();
            for (LauncherActivityInfo info : activities) {
                String pkg = info.getComponentName().getPackageName();
                if (pkg.equals(selfPkg)
                        || pkg.equals(PKG_PLAY_STORE)
                        || pkg.equals(PKG_AURORA_STORE)
                        || ALL_DOCK_PACKAGES.contains(pkg)) {
                    continue;
                }
                int flags = info.getApplicationInfo().flags;
                boolean isSystem = (flags & ApplicationInfo.FLAG_SYSTEM) != 0;
                boolean isUpdatedSystem = (flags & ApplicationInfo.FLAG_UPDATED_SYSTEM_APP) != 0;
                if (!isSystem || isUpdatedSystem) {
                    userApps.add(toEntry(info, pm, iconDpi));
                }
            }

            // Mới nhất lên đầu để app vừa tải hiện ngay trên màn hình chính
            userApps.sort((a, b) -> {
                int cmp = Long.compare(b.firstInstallTime, a.firstInstallTime);
                if (cmp != 0) {
                    return cmp;
                }
                return a.label.toString().compareToIgnoreCase(b.label.toString());
            });
            gridApps.addAll(userApps);

            mainHandler.post(() -> {
                if (isFinishing() || isDestroyed()) {
                    return;
                }
                gridAdapter.setItems(gridApps);
                renderDock(dockApps);
            });
        });
    }

    private AppEntry toEntry(LauncherActivityInfo info, PackageManager pm, int iconDpi) {
        String pkg = info.getComponentName().getPackageName();
        int flags = info.getApplicationInfo().flags;
        boolean isSystem = (flags & ApplicationInfo.FLAG_SYSTEM) != 0;
        long firstInstallTime = 0L;
        try {
            PackageInfo pi = pm.getPackageInfo(pkg, 0);
            firstInstallTime = pi.firstInstallTime;
        } catch (PackageManager.NameNotFoundException ignored) {
        }
        Drawable icon = info.getBadgedIcon(iconDpi);
        CharSequence label = info.getLabel();
        return new AppEntry(
                pkg,
                info.getComponentName(),
                info.getUser(),
                label != null ? label : pkg,
                icon,
                firstInstallTime,
                isSystem
        );
    }

    private void renderDock(List<AppEntry> dockApps) {
        dockContainer.removeAllViews();
        if (dockApps.isEmpty()) {
            dockContainer.setVisibility(View.GONE);
            return;
        }
        dockContainer.setVisibility(View.VISIBLE);
        int iconSize = dp(48);
        for (AppEntry entry : dockApps) {
            ItemViews item = createAppItemView(iconSize);
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            item.root.setLayoutParams(lp);
            bindAppItem(item, entry);
            dockContainer.addView(item.root);
        }
    }

    private ItemViews createAppItemView(int iconSizePx) {
        LinearLayout container = new LinearLayout(this);
        container.setOrientation(LinearLayout.VERTICAL);
        container.setGravity(Gravity.CENTER_HORIZONTAL);
        container.setPadding(dp(4), dp(6), dp(4), dp(6));
        container.setBackground(createItemRipple());
        container.setClickable(true);
        container.setLongClickable(true);

        ImageView iconView = new ImageView(this);
        iconView.setScaleType(ImageView.ScaleType.FIT_CENTER);
        LinearLayout.LayoutParams iconParams = new LinearLayout.LayoutParams(iconSizePx, iconSizePx);
        iconView.setLayoutParams(iconParams);

        TextView labelView = new TextView(this);
        LinearLayout.LayoutParams labelParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT);
        labelParams.topMargin = dp(4);
        labelView.setLayoutParams(labelParams);
        labelView.setGravity(Gravity.CENTER);
        labelView.setTextColor(Color.WHITE);
        labelView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f);
        labelView.setSingleLine(true);
        labelView.setEllipsize(TextUtils.TruncateAt.END);
        labelView.setShadowLayer(3f, 0f, 1.5f, 0xCC000000);

        container.addView(iconView);
        container.addView(labelView);
        return new ItemViews(container, iconView, labelView);
    }

    private void bindAppItem(ItemViews views, AppEntry entry) {
        views.icon.setImageDrawable(entry.icon);
        views.label.setText(entry.label);
        views.root.setOnClickListener(v -> launchApp(v, entry));
        views.root.setOnLongClickListener(v -> {
            showAppMenu(v, entry);
            return true;
        });
    }

    private void launchApp(View sourceView, AppEntry entry) {
        if (launcherApps == null) {
            return;
        }
        if (PKG_PLAY_STORE.equals(entry.packageName)) {
            launchPlayStoreOrSignIn(sourceView, entry);
            return;
        }
        launchAppDirect(sourceView, entry);
    }

    private void launchAppDirect(View sourceView, AppEntry entry) {
        if (launcherApps == null) {
            return;
        }
        int[] loc = new int[2];
        sourceView.getLocationOnScreen(loc);
        Rect bounds = new Rect(
                loc[0], loc[1],
                loc[0] + sourceView.getWidth(),
                loc[1] + sourceView.getHeight());
        lastLaunchPkg = entry.packageName;
        lastLaunchLabel = entry.label;
        lastLaunchAtMs = SystemClock.elapsedRealtime();
        try {
            launcherApps.startMainActivity(entry.componentName, entry.user, bounds, null);
        } catch (ActivityNotFoundException | SecurityException e) {
            if (!launchByPackageIntent(entry.packageName)) {
                lastLaunchPkg = null;
                lastLaunchLabel = null;
                scheduleReload();
                showToast(entry.label + " is updating or unavailable");
            }
        }
    }

    private boolean launchByPackageIntent(String packageName) {
        try {
            Intent intent = getPackageManager().getLaunchIntentForPackage(packageName);
            if (intent == null) {
                return false;
            }
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED);
            startActivity(intent);
            return true;
        } catch (ActivityNotFoundException | SecurityException ignored) {
            return false;
        }
    }

    private void handleLaunchBounce(String pkg, CharSequence label, int count) {
        if (ioExecutor.isShutdown() || !isSafePackageName(pkg)) {
            return;
        }
        ioExecutor.execute(() -> {
            boolean activeDownload = hasActiveInstallSession(pkg);
            if (activeDownload) {
                scheduleReload();
                mainHandler.post(() -> showToast("Updating " + label + "... please wait"));
                return;
            }
            boolean cleaned = abandonStuckSessionsForPackage(pkg);
            if (cleaned) {
                scheduleReload();
            }
            long now = SystemClock.elapsedRealtime();
            if ((cleaned || count >= 2) && now - lastRecoveryAtMs > 15000L) {
                lastRecoveryAtMs = now;
                forceStopPackage(pkg);
                scheduleReload();
                mainHandler.postDelayed(() -> {
                    if (isDestroyed() || isFinishing()) {
                        return;
                    }
                    // Do not set lastLaunchPkg here so a single recovery never loops.
                    if (!launchByPackageIntent(pkg)) {
                        showToast("Cannot open " + label);
                    }
                }, 350L);
            } else if (count == 1) {
                scheduleReload();
            }
        });
    }

    private boolean hasActiveInstallSession(String pkg) {
        try {
            PackageInstaller pi = getPackageManager().getPackageInstaller();
            for (PackageInstaller.SessionInfo info : pi.getAllSessions()) {
                if (pkg.equals(info.getAppPackageName()) && info.isActive() && !info.isSealed()) {
                    return true;
                }
            }
        } catch (Exception ignored) {
        }
        return false;
    }

    private boolean abandonStuckSessionsForPackage(String pkg) {
        // Clear sealed-but-uncommitted sessions (e.g. wedged Play Store split installs) for this package.
        String cmd = "dumpsys package | awk -v pkg='" + pkg + "' '"
                + "/^Active install sessions:/{in_act=1; next} "
                + "/^Finalized install sessions:/{in_act=0} "
                + "in_act && /Session [0-9]+:/{if (sid && mpkg==pkg && uncomm && sealed) print sid; sid=$2; sub(\":\",\"\",sid); mpkg=\"\"; uncomm=0; sealed=0} "
                + "in_act && /appPackageName=/{for(i=1;i<=NF;i++) if($i~/^appPackageName=/){mpkg=substr($i,16)}} "
                + "in_act && /mCommitted=false/{uncomm=1} "
                + "in_act && /mSealed=true/{sealed=1} "
                + "END{if (sid && mpkg==pkg && uncomm && sealed) print sid}' | "
                + "while read -r id; do [ -n \"$id\" ] && pm install-abandon \"$id\" >/dev/null 2>&1 && echo \"$id\"; done";
        String out = runRootShell(cmd, 3000L);
        return out != null && !out.trim().isEmpty();
    }

    private void forceStopPackage(String pkg) {
        runRootShell("am force-stop " + pkg, 2000L);
    }

    private String runRootShell(String cmd, long timeoutMs) {
        try {
            long secs = Math.max(1L, (timeoutMs + 999L) / 1000L);
            java.lang.Process p = new ProcessBuilder("su", "0", "timeout", String.valueOf(secs), "sh", "-c", cmd)
                    .redirectErrorStream(true).start();
            byte[] buf = p.getInputStream().readAllBytes();
            if (p.waitFor(timeoutMs + 500L, TimeUnit.MILLISECONDS)) {
                return new String(buf);
            }
            p.destroyForcibly();
        } catch (Exception ignored) {
        }
        return null;
    }

    private static boolean isSafePackageName(String pkg) {
        if (pkg == null || pkg.isEmpty() || pkg.length() > 160) {
            return false;
        }
        for (int i = 0; i < pkg.length(); i++) {
            char c = pkg.charAt(i);
            boolean ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
                    || (c >= '0' && c <= '9') || c == '.' || c == '_';
            if (!ok) {
                return false;
            }
        }
        return true;
    }

    private void showToast(CharSequence msg) {
        if (isDestroyed() || isFinishing()) {
            return;
        }
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show();
    }

    private void launchPlayStoreOrSignIn(View sourceView, AppEntry entry) {
        ioExecutor.execute(() -> {
            boolean signedIn = hasGoogleAccount();
            mainHandler.post(() -> {
                if (isDestroyed() || isFinishing()) {
                    return;
                }
                if (signedIn) {
                    launchAppDirect(sourceView, entry);
                    return;
                }
                // Bypass Play Store's UnauthenticatedMainActivity ("Cancel updates") and open Google Sign-in directly.
                AccountManager.get(this).addAccount(
                        "com.google",
                        null,
                        null,
                        null,
                        this,
                        future -> {
                            try {
                                Bundle res = future.getResult();
                                if (res != null && res.containsKey(AccountManager.KEY_ACCOUNT_NAME)) {
                                    getSharedPreferences("anyhome", MODE_PRIVATE)
                                            .edit().putBoolean("google_signed_in", true).apply();
                                    launchAppDirect(sourceView, entry);
                                }
                            } catch (OperationCanceledException ignored) {
                            } catch (Exception e) {
                                launchAppDirect(sourceView, entry);
                            }
                        },
                        mainHandler);
            });
        });
    }

    private boolean hasGoogleAccount() {
        try {
            if (AccountManager.get(this).getAccountsByType("com.google").length > 0) {
                return true;
            }
        } catch (SecurityException ignored) {
        }
        try {
            java.lang.Process p = new ProcessBuilder("su", "0", "sh", "-c", "dumpsys account | grep -q 'type=com.google'")
                    .redirectErrorStream(true).start();
            if (p.waitFor(1500, TimeUnit.MILLISECONDS)) {
                return p.exitValue() == 0;
            }
            p.destroyForcibly();
        } catch (Exception ignored) {
        }
        return getSharedPreferences("anyhome", MODE_PRIVATE).getBoolean("google_signed_in", false);
    }

    private void showAppMenu(View anchor, AppEntry entry) {
        PopupMenu popup = new PopupMenu(this, anchor);
        popup.getMenu().add(0, MENU_APP_INFO, 0, "App info");
        if (!entry.isSystemApp) {
            popup.getMenu().add(0, MENU_UNINSTALL, 1, "Uninstall");
        }
        popup.setOnMenuItemClickListener(item -> {
            int id = item.getItemId();
            if (id == MENU_APP_INFO) {
                Intent intent = new Intent(
                        Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                        Uri.fromParts("package", entry.packageName, null));
                intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                safeStartActivity(intent);
                return true;
            } else if (id == MENU_UNINSTALL) {
                Intent intent = new Intent(
                        Intent.ACTION_DELETE,
                        Uri.fromParts("package", entry.packageName, null));
                intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                safeStartActivity(intent);
                return true;
            }
            return false;
        });
        popup.show();
    }

    private void safeStartActivity(Intent intent) {
        try {
            startActivity(intent);
        } catch (ActivityNotFoundException | SecurityException ignored) {
        }
    }

    private Drawable createItemRipple() {
        GradientDrawable mask = new GradientDrawable();
        mask.setColor(Color.WHITE);
        mask.setCornerRadius(dp(16));
        return new RippleDrawable(ColorStateList.valueOf(0x40FFFFFF), null, mask);
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private final class AppGridAdapter extends BaseAdapter {
        private final List<AppEntry> items = new ArrayList<>();
        private final int iconSizePx = dp(52);

        void setItems(List<AppEntry> newItems) {
            items.clear();
            items.addAll(newItems);
            notifyDataSetChanged();
        }

        @Override
        public int getCount() {
            return items.size();
        }

        @Override
        public AppEntry getItem(int position) {
            return items.get(position);
        }

        @Override
        public long getItemId(int position) {
            return position;
        }

        @Override
        public View getView(int position, View convertView, ViewGroup parent) {
            ItemViews holder;
            if (convertView == null) {
                holder = createAppItemView(iconSizePx);
                holder.root.setLayoutParams(new AbsListView.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT));
                holder.root.setTag(holder);
            } else {
                holder = (ItemViews) convertView.getTag();
            }
            bindAppItem(holder, items.get(position));
            return holder.root;
        }
    }

    private static final class ItemViews {
        final LinearLayout root;
        final ImageView icon;
        final TextView label;

        ItemViews(LinearLayout root, ImageView icon, TextView label) {
            this.root = root;
            this.icon = icon;
            this.label = label;
        }
    }

    private static final class AppEntry {
        final String packageName;
        final ComponentName componentName;
        final UserHandle user;
        final CharSequence label;
        final Drawable icon;
        final long firstInstallTime;
        final boolean isSystemApp;

        AppEntry(
                String packageName,
                ComponentName componentName,
                UserHandle user,
                CharSequence label,
                Drawable icon,
                long firstInstallTime,
                boolean isSystemApp) {
            this.packageName = packageName;
            this.componentName = componentName;
            this.user = user;
            this.label = label;
            this.icon = icon;
            this.firstInstallTime = firstInstallTime;
            this.isSystemApp = isSystemApp;
        }
    }
}
