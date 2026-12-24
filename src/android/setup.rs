use super::*;

// Order matches SetupFlow.java. The icon indices reuse the control center symbols.
const PAGES: [(&str, &str, &str, i32); 12] = [
    ("", "", "", -1),
    (
        "altvOSのセットアップ",
        "リモコンの矢印キーで選び、OKを押してください。「戻る」で後回しにできます。",
        "続ける",
        -1,
    ),
    (
        "Wi-Fiネットワーク",
        "ネットワーク名の表示と周囲のネットワーク検索には、正確な位置情報へのアクセスが必要です。",
        "許可する",
        4,
    ),
    (
        "Bluetooth",
        "接続中のリモコン、ヘッドホン、ゲームパッドを表示するため、付近のデバイスへのアクセスを許可してください。",
        "許可する",
        14,
    ),
    (
        "おすすめ",
        "テレビ番組へのアクセスを許可すると、Android TVアプリのおすすめをホーム画面に表示できます。",
        "許可する",
        15,
    ),
    (
        "プロフィール写真",
        "アバターの代わりに写真を使うには連絡先へのアクセスが必要です。altvOSはこの端末の自分のプロフィール写真だけを読み取ります。",
        "写真を使う",
        2,
    ),
    (
        "画面タイマー",
        "コントロールセンターから画面オフ時間を設定できるよう、altvOSにシステム設定の変更を許可してください。",
        "設定を開く",
        1,
    ),
    (
        "おやすみモード",
        "コントロールセンターから静かにできるよう、altvOSにおやすみモードの管理を許可してください。",
        "設定を開く",
        5,
    ),
    (
        "電源メニュー",
        "ユーザー補助で「altvOS・電源メニュー」を有効にしてください。このサービスは電源メニューを開くだけで、画面の内容は読み取りません。",
        "設定を開く",
        3,
    ),
    (
        "altvOSの更新",
        "altvOSの更新のため、この提供元からのアプリのインストールを許可してください。各インストールはAndroidで確認が必要です。",
        "設定を開く",
        16,
    ),
    (
        "ホーム画面",
        "altvOSを既定のホーム画面にしますか？リモコンのホームボタンでaltvOSが開くようになります。",
        "altvOSを選ぶ",
        0,
    ),
    ("", "", "", -1),
];

impl State {
    pub(super) fn setup(&mut self, ui: &Launcher, command: i32) {
        let status = self
            .android
            .call(|env, a| {
                env.call_method(a, "setupAction", "(I)I", &[JValue::Int(command)])?
                    .i()
            })
            .unwrap_or(-1);
        ui.set_setup_waiting(status == -2);
        if status == -2 {
            return;
        }
        let index = status % 100;
        let Some(&(title, body, button, icon)) = PAGES.get(index as usize) else {
            if ui.get_setup_page() >= 0 {
                ui.set_setup_page(-1);
                self.android.avatar(ui);
                self.sync_focus_inner(ui, true);
            }
            return;
        };
        let declined = status >= 100;
        ui.set_setup_title(title.into());
        ui.set_setup_body(body.into());
        ui.set_setup_icon(icon);
        ui.set_setup_button(
            if declined {
                "もう一度"
            } else {
                button
            }
            .into(),
        );
        ui.set_setup_declined(declined);
        ui.set_setup_secondary(declined);
        ui.set_setup_page(index);
    }
}
