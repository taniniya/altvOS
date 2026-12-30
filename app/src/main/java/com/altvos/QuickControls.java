package com.altvos;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.app.NotificationManager;
import android.bluetooth.BluetoothAdapter;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.location.LocationManager;
import android.media.AudioDeviceInfo;
import android.media.AudioManager;
import android.media.tv.TvContract;
import android.media.tv.TvInputInfo;
import android.media.tv.TvInputManager;
import android.net.wifi.ScanResult;
import android.net.wifi.WifiManager;
import android.net.wifi.WifiNetworkSuggestion;
import android.os.Build;
import android.provider.Settings;
import android.text.InputType;
import android.view.WindowManager;
import android.view.accessibility.AccessibilityManager;
import android.widget.EditText;
import android.widget.Toast;
import com.altvos.DeviceSettings.Row;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.Locale;

final class QuickControls {
    static final int ADD = 82;
    private final LauncherActivity host;
    private volatile String status = "";
    private volatile String query = "";
    private volatile String target = "";
    private final ArrayList<Row> menu = new ArrayList<>();

    QuickControls(LauncherActivity host) { this.host = host; }

    private boolean granted(String key) {
        return host.checkSelfPermission(key) == PackageManager.PERMISSION_GRANTED;
    }

    private void add(String title, String value, String action) {
        menu.add(new Row(title, value, action));
    }

    private void section(String title, int id) { add(title, "", "q:" + id); }

    static final int WIFI_PERMISSION = 83;
    private boolean askedWifi;

    // Enter once per click. rows() also runs on the periodic refresh.
    void enterWifi() {
        try {
            if (wifi() != null && wifi().isWifiEnabled()) {
                if (granted(Manifest.permission.ACCESS_FINE_LOCATION)) afterPermission();
                else if (!askedWifi) requestWifi();
            }
        } catch (RuntimeException unavailable) {
            // The panel can still offer system settings.
        }
    }

    private void requestWifi() {
        askedWifi = true;
        host.runOnUiThread(() -> {
            host.requestPermissions(new String[]{Manifest.permission.ACCESS_COARSE_LOCATION,
                    Manifest.permission.ACCESS_FINE_LOCATION}, WIFI_PERMISSION);
        });
    }

    void afterPermission() {
        if (!granted(Manifest.permission.ACCESS_FINE_LOCATION)) return;
        try {
            if (wifi() != null) wifi().startScan();
        } catch (RuntimeException ignored) {
            // Android may throttle scans. Keep the last available results.
        }
    }

    private Intent rebootIntent(DeviceSettings settings) {
        Intent restart = new Intent("com.android.tv.settings.REBOOT_DEVICE")
                .setPackage("com.android.tv.settings");
        return host.getPackageManager().resolveActivity(restart,
                PackageManager.MATCH_SYSTEM_ONLY | PackageManager.MATCH_DEFAULT_ONLY) != null
                && settings.available(restart) ? restart : null;
    }

    private void power(DeviceSettings settings) {
        if (!PowerMenuService.ready()) {
            add(Language.t("quick.enable_power"), "", Settings.ACTION_ACCESSIBILITY_SETTINGS);
            return;
        }
        add(Language.t("control.power"), "", "q:3");
        if (rebootIntent(settings) != null) add(Language.t("quick.reboot"), "", "q:restart");
    }

    private Intent inputIntent(TvInputInfo input) {
        return new Intent(Intent.ACTION_VIEW, TvContract.buildChannelUriForPassthroughInput(input.getId()));
    }

    private boolean selectable(TvInputInfo input) {
        return input != null && input.getType() == TvInputInfo.TYPE_HDMI && input.getParentId() == null
                && !input.isHidden(host) && host.settings().available(inputIntent(input));
    }

    // Only physical inputs on this Android device. CEC children share a port.
    private void inputs() {
        TvInputManager manager = host.getSystemService(TvInputManager.class);
        if (manager != null) {
            for (TvInputInfo input : manager.getTvInputList()) {
                if (!selectable(input)) continue;
                CharSequence label = input.loadCustomLabel(host);
                if (label == null) label = input.loadLabel(host);
                int state = manager.getInputState(input.getId());
                add(label == null ? "HDMI" : label.toString(),
                        state == TvInputManager.INPUT_STATE_DISCONNECTED ? Language.t("quick.no_signal") : "",
                        "q:input:" + input.getId());
            }
        }
        if (menu.isEmpty()) add(Language.t("quick.no_hdmi"), "", "");
    }

    private boolean selectInput(String id) {
        TvInputManager manager = host.getSystemService(TvInputManager.class);
        TvInputInfo input = manager == null ? null : manager.getTvInputInfo(id);
        if (!selectable(input)) return false;
        host.startActivity(inputIntent(input));
        return true;
    }

    Row[] rows(int id, DeviceSettings settings, boolean panel) {
        menu.clear();
        try {
            switch (id) {
                case 2:
                    for (Row r : settings.list("look")) if (r.action.equals("page:usericon")) menu.add(r);
                    for (Row r : settings.list("accounts")) menu.add(r);
                    break;
                case 3:
                    if (panel) { power(settings); break; }
                    add(Language.t("quick.power_menu"), PowerMenuService.ready() ? Language.t("quick.ready") : Language.t("quick.configure"), "q:3");
                    add(Language.t("quick.power_service"), PowerMenuService.ready() ? Language.t("on") : Language.t("off"), Settings.ACTION_ACCESSIBILITY_SETTINGS);
                    break;
                case 4: networks(panel); break;
                case 5:
                    NotificationManager n = host.getSystemService(NotificationManager.class);
                    int filter = n.getCurrentInterruptionFilter();
                    String mode = filter == 1 ? Language.t("off") : filter == 2 ? Language.t("quick.priority") :
                            filter == 3 ? Language.t("quick.silence") : filter == 4 ? Language.t("quick.alarms") : Language.t("unknown");
                    add(Language.t("quick.dnd"), mode, "");
                    if (n.isNotificationPolicyAccessGranted()) {
                        add(Language.t("quick.priority_only"), "", "q:priority");
                        add(Language.t("quick.dnd_off"), "", "q:normal");
                    } else add(Language.t("quick.allow_control"), "", Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS);
                    section(Language.t("quick.android_rules"), id);
                    break;
                case 6:
                    for (Row r : settings.list("media")) if (r.action.equals("volume") || (r.action.isEmpty() && r.label.equals(Language.t("settings.volume")))) {
                        add(Language.t("quick.volume_adjust"), r.value, r.action);
                    }
                    section(Language.t("settings.sound"), id);
                    for (AudioDeviceInfo d : host.getSystemService(AudioManager.class).getDevices(AudioManager.GET_DEVICES_OUTPUTS))
                        add(Language.t("quick.output"), d.getProductName().toString(), "");
                    break;
                case 7:
                    for (Row r : settings.list("sleep")) menu.add(r);
                    break;
                case 8:
                    for (Row r : settings.list("remotes")) menu.add(r);
                    BluetoothAdapter adapter = BluetoothAdapter.getDefaultAdapter();
                    if (adapter != null) {
                        if (Build.VERSION.SDK_INT >= 31 && host.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                                != PackageManager.PERMISSION_GRANTED)
                            add(Language.t("quick.show_bonded"), "", "q:bluetooth");
                        else if (adapter.isEnabled()) {
                            for (android.bluetooth.BluetoothDevice d : adapter.getBondedDevices())
                                add(Language.t("quick.bonded"), d.getName()==null ? "Bluetooth" : d.getName(), "q:8");
                        } else add("Bluetooth", Language.t("off"), "q:8");
                    }
                    break;
                case 9:
                    for (Row r : settings.list("access")) menu.add(r);
                    AccessibilityManager manager = host.getSystemService(AccessibilityManager.class);
                    for (android.accessibilityservice.AccessibilityServiceInfo service :
                            manager.getEnabledAccessibilityServiceList(-1))
                        add(service.getResolveInfo().loadLabel(host.getPackageManager()).toString(), Language.t("on"), "q:9");
                    break;
                case 10:
                    if (panel) { inputs(); break; }
                    if (host.hasParentalControls()) section(Language.t("quick.parental"), id);
                    add(Language.t("quick.device_lock"), host.getSystemService(android.app.KeyguardManager.class).isDeviceSecure()
                            ? Language.t("quick.lock_on") : Language.t("quick.lock_off"), Settings.ACTION_SECURITY_SETTINGS);
                    add(Language.t("settings.privacy"), "", Settings.ACTION_PRIVACY_SETTINGS);
                    break;
                case 11:
                    String term = query;
                    add(Language.t("quick.find_app"), term, "q:search");
                    section(Language.t("quick.android_search"), id);
                    if (!term.isEmpty()) {
                        Locale loc = Language.locale();
                        String needle = term.toLowerCase(loc);
                        for (LauncherActivity.AppEntry a : host.installedApps())
                            if (a.info != null && a.title.toLowerCase(loc).contains(needle))
                                add(a.title, "", "q:launch:" + a.packageName);
                        if (menu.size()==2) add(Language.t("quick.no_matches"), "", "");
                    }
                    break;
            }
        } catch (RuntimeException unavailable) { add(Language.t("quick.no_data"), "", ""); }
        if (menu.isEmpty()) section(Language.t("quick.open_android"), id);
        return menu.toArray(new Row[0]);
    }

    private WifiManager wifi() { return host.getApplicationContext().getSystemService(WifiManager.class); }

    private void networks(boolean panel) {
        WifiManager wifi = wifi();
        String name = host.network();
        if (!target.isEmpty() && target.equals(name)) { status = Language.t("connected"); target = ""; }
        if (panel) {
            if (!name.isEmpty()) menu.add(new Row(name, Language.t("connected"), "q:4", -1));
        } else add(Language.t("quick.connection"), host.connection(), "");
        if (!status.isEmpty() && !(panel && status.equals(Language.t("connected")))) add(status, "", "");
        if (!panel) section(Language.t("quick.wifi_android"), 4);
        if (wifi == null || !wifi.isWifiEnabled()) { add("Wi-Fi", Language.t("off"), "q:4"); return; }
        if (host.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED) {
            if (panel) {
                boolean retry = host.shouldShowRequestPermissionRationale(Manifest.permission.ACCESS_FINE_LOCATION);
                add(Language.t("quick.allow_scan"), "", retry ? "q:wifiPermission" : "app:" + host.getPackageName());
                section(Language.t("quick.wifi_settings"), 4);
                return;
            }
            add(Language.t("quick.allow_scan"), "", "q:location");
            add(Language.t("settings.permissions"), "", "app:" + host.getPackageName());
            return;
        }
        if (Build.VERSION.SDK_INT>=28 && !host.getSystemService(LocationManager.class).isLocationEnabled()) {
            add(Language.t("quick.enable_location"), "", Settings.ACTION_LOCATION_SOURCE_SETTINGS);
            return;
        }
        if (!panel) add(Language.t("quick.refresh"), "", "q:scan");
        ArrayList<ScanResult> scans = new ArrayList<>(wifi.getScanResults());
        scans.sort((a,b) -> Integer.compare(b.level,a.level));
        HashSet<String> seen = new HashSet<>();
        for (ScanResult scan : scans) {
            String ssid = scan.SSID;
            if (ssid == null || ssid.isEmpty()) continue;
            String caps = scan.capabilities;
            String type = caps.contains("PSK") ? "psk" : caps.contains("SAE") ? "sae" :
                    caps.matches(".*(WEP|EAP|OWE|WAPI|RSN|WPA).*") ? "system" : "open";
            if (panel && ssid.equals(name)) continue;
            if (!seen.add(type+":"+ssid)) continue;
            String action = Build.VERSION.SDK_INT < 30 || type.equals("system") ? "q:4" : "q:join:"+type+":"+ssid;
            if (panel) {
                menu.add(new Row(ssid, type.equals("open") ? Language.t("quick.open_network") : "", action,
                        1 + WifiManager.calculateSignalLevel(scan.level, 4)));
            } else {
                add(ssid, (ssid.equals(name) ? Language.t("online") + " " : type.equals("open") ? Language.t("quick.open_network") + " " : "") +
                        Language.t("quick.dbm", scan.level), action);
            }
        }
        if (panel) {
            add(seen.isEmpty() ? Language.t("quick.scan") : Language.t("quick.refresh"), "", "q:refreshWifi");
            section(Language.t("quick.wifi_settings"), 4);
        } else if (seen.isEmpty()) add(Language.t("quick.no_visible"), "", "");
    }

    boolean apply(String action) {
        try {
            switch (action) {
                case "wifiPermission": requestWifi(); return true;
                case "refreshWifi": afterPermission(); return true;
                case "restart":
                    Intent restart = rebootIntent(host.settings());
                    if (restart == null || !PowerMenuService.ready()) return false;
                    host.startActivity(restart);
                    return true;
                case "location":
                    host.runOnUiThread(() -> host.requestPermissions(new String[]{
                            Manifest.permission.ACCESS_COARSE_LOCATION,Manifest.permission.ACCESS_FINE_LOCATION},80));
                    return true;
                case "bluetooth":
                    if (Build.VERSION.SDK_INT < 31) return false;
                    host.runOnUiThread(() -> host.requestPermissions(new String[]{Manifest.permission.BLUETOOTH_CONNECT},81));
                    return true;
                case "scan":
                    status = wifi().startScan() ? Language.t("quick.scan_requested") : Language.t("quick.last_scan");
                    return true;
                case "priority": case "normal":
                    host.getSystemService(NotificationManager.class).setInterruptionFilter(
                            action.equals("normal") ? NotificationManager.INTERRUPTION_FILTER_ALL :
                                    NotificationManager.INTERRUPTION_FILTER_PRIORITY);
                    return true;
                case "search":
                    host.runOnUiThread(() -> editor(null,null));
                    return true;
                default:
                    if (action.startsWith("input:")) return selectInput(action.substring(6));
                    if (action.startsWith("join:")) {
                        String[] parts = action.split(":",3);
                        host.runOnUiThread(() -> editor(parts[1],parts[2]));
                        return true;
                    }
                    if (action.startsWith("launch:")) {
                        for (LauncherActivity.AppEntry a : host.installedApps()) {
                            if (a.info!=null && a.packageName.equals(action.substring(7))) {
                                host.startActivity(new Intent(Intent.ACTION_MAIN).addCategory(a.category)
                                        .setClassName(a.packageName,a.activityName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                                return true;
                            }
                        }
                        return false;
                    }
                    return host.control(Integer.parseInt(action));
            }
        } catch (RuntimeException unavailable) { return false; }
    }

    private void hideKeyboard(EditText field) {
        if (field.getWindowToken()!=null)
            host.getSystemService(android.view.inputmethod.InputMethodManager.class)
                    .hideSoftInputFromWindow(field.getWindowToken(),0);
    }

    private void editor(String type, String ssid) {
        if (host.isFinishing() || host.isDestroyed()) return;
        boolean search = type==null;
        boolean open = "open".equals(type);
        EditText text = new EditText(host);
        text.setInputType(InputType.TYPE_CLASS_TEXT | (search ? 0 : InputType.TYPE_TEXT_VARIATION_PASSWORD));
        text.setSaveEnabled(false);
        text.setSingleLine(true);
        text.setImeOptions(search ? android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH
                : android.view.inputmethod.EditorInfo.IME_ACTION_DONE);
        if (search) { text.setText(query); text.selectAll(); }
        AlertDialog.Builder builder = new AlertDialog.Builder(host)
                .setTitle(search ? Language.t("quick.find_app") : ssid)
                .setNegativeButton(Language.t("dialog.cancel"), (dialog,which) -> hideKeyboard(text))
                .setOnCancelListener(dialog -> hideKeyboard(text))
                .setPositiveButton(search ? Language.t("quick.find") : Language.t("dialog.continue"), (dialog,which) -> {
                    hideKeyboard(text);
                    if (search) query = text.getText().toString().trim();
                    else if (Build.VERSION.SDK_INT>=30) join(type,ssid,text.getText().toString());
                });
        if (open) builder.setMessage(Language.t("quick.join_open"));
        else builder.setView(text);
        AlertDialog dialog = builder.show();
        if (!open) {
            text.setOnEditorActionListener((v, action, key) -> {
                if (action != android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH
                        && action != android.view.inputmethod.EditorInfo.IME_ACTION_DONE) return false;
                dialog.getButton(AlertDialog.BUTTON_POSITIVE).performClick();
                return true;
            });
            text.requestFocus();
            dialog.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM);
            dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
        }
    }

    private void join(String type,String ssid,String password) {
        if (Build.VERSION.SDK_INT < 30) return;
        try {
            WifiNetworkSuggestion.Builder b = new WifiNetworkSuggestion.Builder().setSsid(ssid);
            if ("psk".equals(type)) b.setWpa2Passphrase(password);
            else if ("sae".equals(type)) b.setWpa3Passphrase(password);
            ArrayList<WifiNetworkSuggestion> list = new ArrayList<>();
            list.add(b.build());
            target = ssid;
            host.startActivityForResult(new Intent(Settings.ACTION_WIFI_ADD_NETWORKS)
                    .putParcelableArrayListExtra(Settings.EXTRA_WIFI_NETWORK_LIST,list),ADD);
        } catch (IllegalArgumentException bad) {
            Toast.makeText(host, Language.t("quick.bad_network"), Toast.LENGTH_LONG).show();
        } catch (RuntimeException unavailable) {
            status = Language.t("quick.join_android");
        }
    }

    void result(int result, Intent data) {
        if (Build.VERSION.SDK_INT < 30) return;
        ArrayList<Integer> codes = data==null ? null : data.getIntegerArrayListExtra(Settings.EXTRA_WIFI_NETWORK_RESULT_LIST);
        if (result != Activity.RESULT_OK) { target = ""; status = Language.t("quick.join_cancelled"); }
        else if (codes==null || codes.isEmpty()) status = Language.t("quick.check_connection");
        else if (codes.get(0)==Settings.ADD_WIFI_RESULT_SUCCESS) status = Language.t("quick.network_saved");
        else if (codes.get(0)==Settings.ADD_WIFI_RESULT_ALREADY_EXISTS) status = Language.t("quick.already_saved");
        else status = Language.t("quick.join_failed");
    }
}
