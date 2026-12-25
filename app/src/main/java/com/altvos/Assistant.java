package com.altvos;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.media.AudioManager;
import android.net.Uri;
import android.os.Bundle;
import android.os.SystemClock;
import android.provider.Settings;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.text.InputType;
import android.view.KeyEvent;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.Toast;
import java.io.BufferedReader;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.Locale;
import java.util.function.Consumer;
import org.json.JSONArray;
import org.json.JSONObject;

// Logic only: the overlay itself is Slint, polled through LauncherActivity
// delegates. Replies are short Japanese; the API key is never logged.
final class Assistant {
    static final int REQUEST_MIC = 91;
    private static final String KEY_PREF = "openrouter_key";
    private static final String EXAMPLES =
            "例：「YouTube開いて」「音量上げて」「次の曲」「今何時？」";

    private final LauncherActivity host;
    private volatile boolean shown;
    private volatile boolean hearing;
    private volatile String user = "";
    private volatile String reply = "";
    // Bumped on close/new command so a late AI answer cannot overwrite state.
    private volatile int generation;
    // Bumped whenever the recognizer is replaced or stopped; stale
    // RecognitionListener callbacks compare against it and drop out.
    private volatile int session;
    private SpeechRecognizer recognizer; // UI thread only

    Assistant(LauncherActivity host) {
        this.host = host;
        // Real Muse (paired gadget) voice call feeds the same overlay:
        // transcript becomes the reply subtitle, phases drive the mic state.
        host.museGadget().setListener(new MuseGadget.Listener() {
            @Override public void onTranscript(String text, boolean done) {
                if (shown && text != null && !text.isEmpty()) reply = text;
            }
            @Override public void onCallPhase(String phase) {
                if (!shown) return;
                hearing = "listening".equals(phase);
                if ("connecting".equals(phase)) reply = "Museに接続中…";
                else if ("listening".equals(phase)
                        && (reply.isEmpty() || reply.startsWith("Museに接続中")
                        || reply.startsWith("Muse VMを起こして")))
                    reply = "聞いています…";
            }
            @Override public void onCallEnded(String reason) {
                hearing = false;
                if (shown && (reply.isEmpty() || reply.startsWith("聞いています")
                        || reply.startsWith("Museに接続中")
                        || reply.startsWith("あと")))
                    reply = "通話を終了しました。マイクボタンでもう一度話せます。"
                            + "文字入力のローカルコマンドも使えます。" + EXAMPLES;
            }
            @Override public void onStatus(String status) {
                if (shown && host.museGadget().isInCall() && status != null
                        && (status.startsWith("あと") || status.startsWith("Muse VMを起こして")))
                    reply = status;
            }
        });
    }

    public void open() {
        if (shown) return;
        shown = true;
        user = "";
        if (host.museGadget().isPaired()) {
            // Paired: opening the overlay starts the real Muse voice call.
            reply = "Museに接続中…";
            startListening();
        } else if (granted()) {
            reply = "聞いています…";
            startListening();
        } else {
            hearing = false;
            reply = "マイクの許可が必要です。許可するか、文字入力でコマンドを送ってください。" + EXAMPLES;
            host.runOnUiThread(() -> {
                if (!host.isFinishing() && !host.isDestroyed())
                    host.requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQUEST_MIC);
            });
        }
    }

    public void close() {
        shown = false;
        hearing = false;
        host.museGadget().stopVoiceCall();
        generation++;
        session++;
        host.runOnUiThread(this::destroyRecognizer);
    }

    public boolean isOpen() { return shown; }
    public String userText() { return user; }
    public String replyText() { return reply; }
    public boolean listening() { return hearing; }

    private boolean granted() {
        return host.checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                == PackageManager.PERMISSION_GRANTED;
    }

    public void startListening() {
        shown = true;
        if (host.museGadget().isPaired()) {
            // Mic button / voice-assist key: realtime Muse voice call.
            // Local commands stay available through the text input path.
            if (host.museGadget().isInCall()) return;
            session++;
            host.runOnUiThread(this::destroyRecognizer);
            user = "";
            hearing = false;
            reply = "Museに接続中…";
            if (!host.museGadget().startVoiceCall())
                reply = "Muse通話を開始できませんでした。文字入力でコマンドを送ってください。"
                        + EXAMPLES;
            return;
        }
        if (!granted()) {
            hearing = false;
            reply = "マイクの許可が必要です。許可するか、文字入力でコマンドを送ってください。" + EXAMPLES;
            host.runOnUiThread(() -> {
                if (!host.isFinishing() && !host.isDestroyed())
                    host.requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQUEST_MIC);
            });
            return;
        }
        if (!SpeechRecognizer.isRecognitionAvailable(host)) {
            hearing = false;
            reply = "この端末では音声認識が使えません。文字入力でコマンドを送ってください。" + EXAMPLES;
            return;
        }
        final int mine = ++session;
        hearing = true;
        reply = "聞いています…（本物のMuseとは未ペアリングです。"
                + "設定→システム→「本物のMuseとペアリング」から接続できます）";
        host.runOnUiThread(() -> {
            if (mine != session || !shown) return;
            destroyRecognizer();
            try {
                recognizer = SpeechRecognizer.createSpeechRecognizer(host);
                recognizer.setRecognitionListener(listener(mine));
                Intent intent = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL,
                                RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                        .putExtra(RecognizerIntent.EXTRA_LANGUAGE, "ja-JP")
                        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_PREFERENCE, "ja-JP")
                        .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
                        .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 3)
                        .putExtra(RecognizerIntent.EXTRA_CALLING_PACKAGE, host.getPackageName());
                recognizer.startListening(intent);
            } catch (RuntimeException unavailable) {
                destroyRecognizer();
                if (mine == session) {
                    hearing = false;
                    reply = "音声認識を開始できませんでした。文字入力でコマンドを送ってください。" + EXAMPLES;
                }
            }
        });
    }

    private void destroyRecognizer() {
        if (recognizer != null) {
            try { recognizer.destroy(); } catch (RuntimeException ignored) { }
            recognizer = null;
        }
    }

    private RecognitionListener listener(final int mine) {
        return new RecognitionListener() {
            private boolean current() { return mine == session && shown; }

            @Override public void onReadyForSpeech(Bundle params) {
                if (current()) { hearing = true; reply = "聞いています…"; }
            }
            @Override public void onBeginningOfSpeech() {
                if (current()) hearing = true;
            }
            @Override public void onRmsChanged(float rmsdB) { }
            @Override public void onBufferReceived(byte[] buffer) { }
            @Override public void onEndOfSpeech() {
                if (current()) hearing = false;
            }
            @Override public void onError(int error) {
                if (!current()) return;
                hearing = false;
                destroyRecognizer();
                switch (error) {
                    case SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS:
                        reply = "マイクの許可がありません。設定で許可するか、文字入力を使ってください。";
                        break;
                    case SpeechRecognizer.ERROR_NO_MATCH:
                    case SpeechRecognizer.ERROR_SPEECH_TIMEOUT:
                        reply = "聞き取れませんでした。もう一度話しかけてください。" + EXAMPLES;
                        break;
                    case SpeechRecognizer.ERROR_NETWORK:
                    case SpeechRecognizer.ERROR_NETWORK_TIMEOUT:
                    case SpeechRecognizer.ERROR_SERVER:
                        reply = "音声認識の通信に失敗しました。文字入力も使えます。" + EXAMPLES;
                        break;
                    case SpeechRecognizer.ERROR_RECOGNIZER_BUSY:
                        reply = "音声認識が混み合っています。少し待ってからもう一度どうぞ。";
                        break;
                    default:
                        reply = "音声認識でエラーが起きました。もう一度試すか、文字入力を使ってください。";
                        break;
                }
            }
            @Override public void onResults(Bundle results) {
                if (!current()) return;
                hearing = false;
                destroyRecognizer();
                ArrayList<String> heard = results == null ? null
                        : results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
                String text = "";
                if (heard != null) for (String candidate : heard) {
                    if (candidate != null && !candidate.trim().isEmpty()) {
                        text = candidate.trim();
                        break;
                    }
                }
                if (text.isEmpty()) {
                    reply = "聞き取れませんでした。もう一度話しかけてください。" + EXAMPLES;
                    return;
                }
                user = text;
                handleCommand(text);
            }
            @Override public void onPartialResults(Bundle partial) {
                if (!current() || partial == null) return;
                ArrayList<String> heard =
                        partial.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
                if (heard != null && !heard.isEmpty() && heard.get(0) != null
                        && !heard.get(0).trim().isEmpty())
                    user = heard.get(0).trim();
            }
            @Override public void onEvent(int eventType, Bundle params) { }
        };
    }

    public void submitText(String text) {
        if (text == null || text.trim().isEmpty()) return;
        host.museGadget().stopVoiceCall();
        shown = true;
        hearing = false;
        session++;
        host.runOnUiThread(this::destroyRecognizer);
        user = text.trim();
        handleCommand(user);
    }

    public void promptText() {
        host.museGadget().stopVoiceCall();
        session++;
        hearing = false;
        host.runOnUiThread(this::destroyRecognizer);
        showEditor(host, "コマンドを入力", null, "例：音量を上げて", "", false,
                "実行", null, null, this::submitText);
    }

    public static String apiKey(LauncherActivity host) {
        if (host == null) return "";
        String key = host.getPreferences(Activity.MODE_PRIVATE).getString(KEY_PREF, "");
        return key == null ? "" : key.trim();
    }

    public static void promptApiKey(LauncherActivity host) {
        showEditor(host, Language.t("settings.openrouter_key"),
                "質問への回答に使います。キーはこの端末内にのみ保存されます。"
                        + "空欄で保存するか「削除」を押すと消えます。",
                "sk-or-...", apiKey(host), true, "保存", "削除",
                () -> {
                    host.getPreferences(Activity.MODE_PRIVATE).edit().remove(KEY_PREF).apply();
                    Toast.makeText(host, "APIキーを削除しました", Toast.LENGTH_SHORT).show();
                },
                value -> {
                    String key = value.trim();
                    if (key.isEmpty()) {
                        host.getPreferences(Activity.MODE_PRIVATE).edit().remove(KEY_PREF).apply();
                        Toast.makeText(host, "APIキーを削除しました", Toast.LENGTH_SHORT).show();
                    } else {
                        host.getPreferences(Activity.MODE_PRIVATE).edit()
                                .putString(KEY_PREF, key).apply();
                        Toast.makeText(host, "APIキーを保存しました", Toast.LENGTH_SHORT).show();
                    }
                });
    }

    // Same dialog shape as QuickControls.editor: the launcher window itself
    // cannot take text input, so the dialog window re-enables the IME.
    static void showEditor(LauncherActivity host, String title, String message,
            String hint, String initial, boolean password, String positive,
            String neutral, Runnable neutralAction, Consumer<String> done) {
        host.runOnUiThread(() -> {
            if (host.isFinishing() || host.isDestroyed()) return;
            EditText text = new EditText(host);
            text.setInputType(InputType.TYPE_CLASS_TEXT
                    | (password ? InputType.TYPE_TEXT_VARIATION_PASSWORD : 0));
            text.setSaveEnabled(false);
            text.setSingleLine(true);
            text.setHint(hint);
            text.setImeOptions(EditorInfo.IME_ACTION_DONE);
            if (!initial.isEmpty()) { text.setText(initial); text.selectAll(); }
            AlertDialog.Builder builder = new AlertDialog.Builder(host)
                    .setTitle(title)
                    .setView(text)
                    .setNegativeButton(Language.t("dialog.cancel"),
                            (dialog, which) -> hideKeyboard(host, text))
                    .setOnCancelListener(dialog -> hideKeyboard(host, text))
                    .setPositiveButton(positive, (dialog, which) -> {
                        hideKeyboard(host, text);
                        done.accept(text.getText().toString());
                    });
            if (message != null) builder.setMessage(message);
            if (neutral != null)
                builder.setNeutralButton(neutral, (dialog, which) -> {
                    hideKeyboard(host, text);
                    if (neutralAction != null) neutralAction.run();
                });
            AlertDialog dialog = builder.show();
            text.setOnEditorActionListener((view, action, key) -> {
                if (action != EditorInfo.IME_ACTION_DONE
                        && action != EditorInfo.IME_ACTION_SEARCH) return false;
                dialog.getButton(AlertDialog.BUTTON_POSITIVE).performClick();
                return true;
            });
            text.requestFocus();
            if (dialog.getWindow() != null) {
                dialog.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM);
                dialog.getWindow().setSoftInputMode(
                        WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
            }
        });
    }

    private static void hideKeyboard(LauncherActivity host, EditText field) {
        if (field.getWindowToken() != null) {
            InputMethodManager ime = host.getSystemService(InputMethodManager.class);
            if (ime != null) ime.hideSoftInputFromWindow(field.getWindowToken(), 0);
        }
    }

    // ---- Local command parser ------------------------------------------------

    private void handleCommand(String raw) {
        generation++;
        hearing = false;
        String text = raw == null ? "" : raw.trim()
                .replaceAll("[。！？!?、]+$", "").trim();
        if (text.isEmpty()) {
            reply = "何をしましょうか。" + EXAMPLES;
            return;
        }
        String c = text.replaceAll("[\\s　]+", "");
        String lower = c.toLowerCase(Locale.ROOT);

        if (c.equals("閉じて") || c.equals("キャンセル") || c.equals("やめて")
                || c.equals("終わり") || c.equals("おわり")) {
            reply = "閉じます。";
            close();
            return;
        }

        // YouTube first: 「XをYouTubeで検索/流して」「YouTubeでXを流して」.
        if (lower.contains("youtube") || c.contains("ユーチューブ") || c.contains("ようつべ")) {
            youtube(youtubeQuery(text));
            return;
        }
        // 「のだを流して」 with a concrete object is a YouTube search;
        // 「音楽を流して」 stays a plain media play below.
        String streamed = streamedObject(c);
        if (streamed != null) {
            youtube(streamed);
            return;
        }

        if (volume(c)) return;

        if (c.contains("スピーカー") || c.contains("音声出力") || c.contains("出力切り替え")
                || c.contains("出力切替")) {
            try {
                String status = host.toggleSpeaker();
                reply = status == null || status.trim().isEmpty()
                        ? "スピーカーを切り替えました。" : status.trim();
            } catch (RuntimeException unavailable) {
                reply = "スピーカーを切り替えられませんでした。";
            }
            return;
        }

        if (media(c)) return;

        if (c.contains("スクリーンセーバー") || c.contains("寝て") || c.contains("おやすみ")
                || c.contains("スリープ")) {
            reply = "スクリーンセーバーを開始します。";
            try { host.startScreensaver(); } catch (RuntimeException ignored) { }
            close();
            return;
        }

        if (settings(c, lower)) return;

        boolean date = c.contains("何日") || c.contains("日付") || c.contains("曜日")
                || c.contains("今日は") && c.contains("日");
        boolean time = c.contains("何時") || c.contains("時刻")
                || c.contains("時間") && (c.contains("教えて") || c.contains("今"));
        if (date || time) {
            Date now = new Date();
            String day = new SimpleDateFormat("yyyy年M月d日 E曜日", Locale.JAPANESE).format(now);
            String clock = new SimpleDateFormat("a h時m分", Locale.JAPANESE).format(now)
                    .replace(" ", "");
            reply = date && time ? "今日は" + day + "、今は" + clock + "です。"
                    : date ? "今日は" + day + "です。" : "今は" + clock + "です。";
            return;
        }

        if (c.contains("こんにちは") || c.contains("こんばんは") || c.contains("おはよう")) {
            reply = "こんにちは。何をしましょうか。" + EXAMPLES;
            return;
        }
        if (c.contains("ありがとう")) {
            reply = "どういたしまして。";
            return;
        }
        if (c.contains("できること") || c.contains("使い方") || c.contains("ヘルプ")
                || c.contains("何ができる")) {
            reply = "アプリ起動、音量・再生操作、YouTube検索、設定、時刻などができます。" + EXAMPLES;
            return;
        }

        if (launchApp(c)) return;

        askAi(text);
    }

    private String youtubeQuery(String text) {
        String q = text.replaceAll("(?i)youtube", "")
                .replace("ユーチューブ", "").replace("ようつべ", "");
        String[] verbs = {"で検索して", "を検索して", "検索して", "で検索", "を検索", "検索",
                "で流して", "を流して", "流して", "で再生して", "を再生して", "再生して",
                "でかけて", "をかけて", "かけて", "で開いて", "を開いて", "開いて",
                "で見たい", "を見たい", "見たい", "で", "を", "して"};
        for (String verb : verbs) q = q.replace(verb, " ");
        return q.replaceAll("[\\s　]+", " ").trim()
                .replaceAll("^[はがにへと、]+", "").replaceAll("[はがにへと、]+$", "").trim();
    }

    private void youtube(String query) {
        String address = query == null || query.isEmpty()
                ? "https://www.youtube.com/"
                : "https://www.youtube.com/results?search_query=" + Uri.encode(query);
        try {
            host.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(address))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            reply = query == null || query.isEmpty()
                    ? "YouTubeを開きます。" : "YouTubeで「" + query + "」を検索します。";
            close();
        } catch (ActivityNotFoundException | SecurityException unavailable) {
            reply = "YouTubeを開けませんでした。";
        }
    }

    private static String streamedObject(String c) {
        String[] suffixes = {"を流して", "をかけて", "を再生して"};
        String[] generic = {"音楽", "曲", "動画", "ビデオ", "メディア", "映画", "テレビ",
                "それ", "これ", "あれ"};
        for (String suffix : suffixes) {
            if (c.endsWith(suffix) && c.length() > suffix.length()) {
                String object = c.substring(0, c.length() - suffix.length());
                for (String word : generic) if (object.equals(word)) return null;
                return object;
            }
        }
        return null;
    }

    private boolean volume(String c) {
        boolean aboutVolume = c.contains("音量") || c.contains("ボリューム") || c.contains("音");
        boolean mute = c.contains("ミュート") || c.contains("消音")
                || c.contains("音を消して") || c.contains("音消して");
        boolean unmute = c.contains("ミュート解除") || c.contains("消音解除")
                || c.contains("音を出して");
        boolean raise = aboutVolume && (c.contains("上げ") || c.contains("大きく")
                || c.contains("アップ")) || c.equals("大きくして") || c.equals("大きく");
        boolean lower = aboutVolume && (c.contains("下げ") || c.contains("小さく")
                || c.contains("ダウン")) || c.equals("小さくして") || c.equals("小さく");
        if (!mute && !unmute && !raise && !lower) return false;
        AudioManager audio = host.getSystemService(AudioManager.class);
        if (audio == null) {
            reply = "音量を変更できませんでした。";
            return true;
        }
        try {
            if (unmute) {
                audio.adjustStreamVolume(AudioManager.STREAM_MUSIC,
                        AudioManager.ADJUST_UNMUTE, 0);
                reply = "ミュートを解除しました。";
            } else if (mute) {
                audio.adjustStreamVolume(AudioManager.STREAM_MUSIC,
                        AudioManager.ADJUST_MUTE, 0);
                reply = "ミュートしました。";
            } else if (audio.isVolumeFixed()) {
                reply = "この端末では音量が固定されています。";
            } else {
                int steps = c.contains("少し") || c.contains("ちょっと") ? 1 : 2;
                int direction = raise ? AudioManager.ADJUST_RAISE : AudioManager.ADJUST_LOWER;
                for (int i = 0; i < steps; i++)
                    audio.adjustStreamVolume(AudioManager.STREAM_MUSIC, direction, 0);
                reply = (raise ? "音量を上げました（" : "音量を下げました（")
                        + audio.getStreamVolume(AudioManager.STREAM_MUSIC) + " / "
                        + audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC) + "）。";
            }
        } catch (RuntimeException unavailable) {
            reply = "音量を変更できませんでした。";
        }
        return true;
    }

    private boolean media(String c) {
        int key;
        String done;
        if (c.contains("次の曲") || c.contains("次へ") || c.contains("スキップ")
                || c.equals("次")) {
            key = KeyEvent.KEYCODE_MEDIA_NEXT;
            done = "次の曲にします。";
        } else if (c.contains("前の曲") || c.contains("前へ") || c.contains("戻して")) {
            key = KeyEvent.KEYCODE_MEDIA_PREVIOUS;
            done = "前の曲に戻します。";
        } else if (c.contains("一時停止") || c.contains("止めて") || c.contains("ストップ")
                || c.contains("ポーズ") || c.equals("停止")) {
            key = KeyEvent.KEYCODE_MEDIA_PAUSE;
            done = "一時停止します。";
        } else if (c.contains("再生") || c.contains("プレイ") || c.contains("流して")
                || c.contains("かけて") || c.contains("続けて")) {
            key = KeyEvent.KEYCODE_MEDIA_PLAY;
            done = "再生します。";
        } else {
            return false;
        }
        AudioManager audio = host.getSystemService(AudioManager.class);
        if (audio == null) {
            reply = "再生操作ができませんでした。";
            return true;
        }
        long now = SystemClock.uptimeMillis();
        audio.dispatchMediaKeyEvent(new KeyEvent(now, now, KeyEvent.ACTION_DOWN, key, 0));
        audio.dispatchMediaKeyEvent(new KeyEvent(now, now, KeyEvent.ACTION_UP, key, 0));
        reply = done;
        return true;
    }

    private boolean settings(String c, String lower) {
        boolean wifi = lower.contains("wifi") || lower.contains("wi-fi")
                || c.contains("ワイファイ");
        boolean bluetooth = lower.contains("bluetooth") || c.contains("ブルートゥース");
        if (wifi && (c.contains("設定") || c.contains("開いて"))) {
            openSettings(Settings.ACTION_WIFI_SETTINGS, "Wi-Fi設定を開きます。");
            return true;
        }
        if (bluetooth && (c.contains("設定") || c.contains("開いて"))) {
            openSettings(Settings.ACTION_BLUETOOTH_SETTINGS, "Bluetooth設定を開きます。");
            return true;
        }
        if ((c.contains("音の設定") || c.contains("サウンド設定"))
                && (c.contains("開いて") || c.contains("設定"))) {
            openSettings(Settings.ACTION_SOUND_SETTINGS, "音の設定を開きます。");
            return true;
        }
        if (c.contains("設定") && (c.contains("開いて") || c.contains("画面")
                || c.equals("設定") || c.endsWith("設定"))) {
            openSettings(Settings.ACTION_SETTINGS, "設定を開きます。");
            return true;
        }
        return false;
    }

    private void openSettings(String action, String done) {
        try {
            host.startActivity(new Intent(action).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            reply = done;
            close();
        } catch (ActivityNotFoundException | SecurityException unavailable) {
            reply = "設定を開けませんでした。";
        }
    }

    private boolean launchApp(String c) {
        String[] verbs = {"を立ち上げて", "立ち上げて", "を開いて", "開いて",
                "を起動して", "起動して", "を起動", "起動", "をつけて", "つけて",
                "を出して", "出して", "を見たい", "見たい", "を観たい", "観たい"};
        boolean asked = false;
        String query = c;
        for (String verb : verbs) {
            if (query.contains(verb)) {
                asked = true;
                query = query.replace(verb, "");
            }
        }
        query = query.replaceAll("^(アプリ)", "").replaceAll("(アプリ)$", "")
                .replaceAll("[をはがにへと、]+$", "").trim();
        String wanted = normalize(query);
        if (wanted.isEmpty()) return false;

        LauncherActivity.AppEntry best = null;
        int bestScore = 0;
        for (LauncherActivity.AppEntry app : host.installedApps()) {
            if (app.info == null || app.activityName.isEmpty() || app.category.isEmpty())
                continue;
            String title = normalize(app.title);
            if (title.isEmpty()) continue;
            int score;
            if (title.equals(wanted)) score = 100;
            else if (title.startsWith(wanted) && wanted.length() >= 2) score = 80;
            else if (wanted.startsWith(title) && title.length() >= 2) score = 70;
            else if (title.contains(wanted) && wanted.length() >= 2) score = 60;
            else if (wanted.contains(title) && title.length() >= 2) score = 50;
            else continue;
            // Among equal scores the shorter title is the closer match.
            score -= Math.min(9, Math.abs(title.length() - wanted.length()));
            if (score > bestScore) {
                bestScore = score;
                best = app;
            }
        }
        if (best == null) {
            if (!asked) return false;
            reply = "「" + query + "」というアプリが見つかりませんでした。";
            return true;
        }
        // A bare app name launches; merely mentioning one in a question
        // (no launch verb, no exact title) falls through to the AI.
        if (!asked && bestScore < 100) return false;
        if (host.openApp(best.packageName, best.activityName, best.category)) {
            reply = best.title + "を開きます。";
            close();
        } else {
            reply = best.title + "を開けませんでした。";
        }
        return true;
    }

    private static String normalize(String value) {
        StringBuilder out = new StringBuilder();
        for (char ch : value.toLowerCase(Locale.ROOT).toCharArray()) {
            if (ch >= '！' && ch <= '～') ch = (char) (ch - '！' + '!');
            if (Character.isLetterOrDigit(ch)) out.append(ch);
        }
        return out.toString();
    }

    // ---- OpenRouter fallback ---------------------------------------------------

    private void askAi(String text) {
        String key = apiKey(host);
        if (key.isEmpty()) {
            reply = "その質問には、本物のMuseとのペアリング（設定→システム）"
                    + "か、OpenRouterのAPIキー登録が必要です。"
                    + EXAMPLES;
            return;
        }
        final int mine = generation;
        hearing = false;
        reply = "考え中…";
        new Thread(() -> {
            String answer;
            try {
                answer = chat(key, text);
            } catch (Exception failed) {
                answer = failed instanceof AiException
                        ? failed.getMessage()
                        : "うまく答えられませんでした。通信状態を確認してください。";
            }
            if (mine == generation && shown) reply = answer;
        }, "altvos-assistant").start();
    }

    private static final class AiException extends Exception {
        AiException(String message) { super(message); }
    }

    private String chat(String key, String text) throws Exception {
        String now = new SimpleDateFormat("yyyy年M月d日 E曜日 a h時m分", Locale.JAPANESE)
                .format(new Date());
        JSONObject body = new JSONObject()
                .put("model", "nvidia/nemotron-3-ultra-550b-a55b:free")
                .put("max_tokens", 800)
                .put("temperature", 0.7)
                .put("messages", new JSONArray()
                        .put(new JSONObject().put("role", "system").put("content",
                                "あなたはテレビ用ランチャーaltvOSのアシスタントです。"
                                        + "日本語で簡潔に、2〜3文以内で答えてください。"
                                        + "天気やニュースなどリアルタイム情報は取得できないので、"
                                        + "分からない場合はその旨を正直に伝えてください。"
                                        + "現在は" + now + "です。"))
                        .put(new JSONObject().put("role", "user").put("content", text)));
        HttpURLConnection connection = (HttpURLConnection)
                new URL("https://openrouter.ai/api/v1/chat/completions").openConnection();
        connection.setConnectTimeout(20000);
        connection.setReadTimeout(20000);
        connection.setRequestMethod("POST");
        connection.setDoOutput(true);
        connection.setUseCaches(false);
        connection.setRequestProperty("Content-Type", "application/json; charset=utf-8");
        connection.setRequestProperty("Authorization", "Bearer " + key);
        connection.setRequestProperty("X-Title", "altvOS");
        try {
            try (OutputStream out = connection.getOutputStream()) {
                out.write(body.toString().getBytes(StandardCharsets.UTF_8));
            }
            int code = connection.getResponseCode();
            if (code == 401 || code == 403)
                throw new AiException("APIキーが正しくないようです。登録し直してください。");
            if (code == 429)
                throw new AiException("混み合っています。少し待ってからもう一度聞いてください。");
            InputStream stream = code == 200
                    ? connection.getInputStream() : connection.getErrorStream();
            if (stream == null) throw new AiException(
                    "うまく答えられませんでした。通信状態を確認してください。");
            StringBuilder json = new StringBuilder();
            try (BufferedReader reader = new BufferedReader(
                    new InputStreamReader(stream, StandardCharsets.UTF_8))) {
                char[] buffer = new char[4096];
                for (int n; (n = reader.read(buffer)) != -1;) {
                    json.append(buffer, 0, n);
                    if (json.length() > 256 * 1024) break;
                }
            }
            if (code != 200) throw new AiException(
                    "うまく答えられませんでした。通信状態を確認してください。");
            JSONArray choices = new JSONObject(json.toString()).optJSONArray("choices");
            if (choices == null || choices.length() == 0) throw new AiException(
                    "うまく答えられませんでした。もう一度聞いてください。");
            JSONObject message = choices.optJSONObject(0) == null ? null
                    : choices.optJSONObject(0).optJSONObject("message");
            String answer = message == null ? "" : contentText(message.opt("content"));
            answer = answer.trim();
            if (answer.isEmpty()) throw new AiException(
                    "うまく答えられませんでした。もう一度聞いてください。");
            return answer.length() > 800 ? answer.substring(0, 800) + "…" : answer;
        } finally {
            connection.disconnect();
        }
    }

    private static String contentText(Object content) {
        if (content instanceof String) return (String) content;
        if (content instanceof JSONArray) {
            StringBuilder out = new StringBuilder();
            JSONArray parts = (JSONArray) content;
            for (int i = 0; i < parts.length(); i++) {
                JSONObject part = parts.optJSONObject(i);
                if (part != null) out.append(part.optString("text"));
            }
            return out.toString();
        }
        return "";
    }
}
