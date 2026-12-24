package com.altvos;

import java.util.Locale;

public final class LanguageTest {
    public static void main(String[] args) {
        assert "ru".equals(Language.resolve(new Locale("ru", "RU")));
        assert "en".equals(Language.resolve(Locale.US));
        assert "ar".equals(Language.resolve(new Locale("ar", "SA")));
        assert "zh-Hans".equals(Language.resolve(Locale.SIMPLIFIED_CHINESE));
        assert "zh-Hans".equals(Language.resolve(new Locale("zh", "CN")));
        assert "zh-Hant".equals(Language.resolve(Locale.TRADITIONAL_CHINESE));
        assert "zh-Hant".equals(Language.resolve(new Locale("zh", "TW")));
        assert "zh-Hant".equals(Language.resolve(new Locale("zh", "HK")));
        assert "ja".equals(Language.resolve(Locale.JAPANESE));
        assert "en".equals(Language.resolve(Locale.FRENCH));
        assert "en".equals(Language.resolve(null));
        assert Language.indexOf(Language.AUTO) == 0;
        assert "auto".equals(Language.codeAt(0));
        assert "ar".equals(Language.codeAt(7));
        assert Language.indexOf("zh-Hant") == 6;

        Language.load(null, new Locale("ru"));
        assert Language.AUTO.equals(Language.preference());
        assert "ru".equals(Language.current());
        assert "Настройки".equals(Language.t("settings"));
        assert !Language.rtl();

        Language.load("auto", Locale.US);
        assert "Settings".equals(Language.t("settings"));

        Language.choose("zh-Hans", Locale.US);
        assert "设置".equals(Language.t("settings"));
        Language.refresh(new Locale("ar"));
        assert "zh-Hans".equals(Language.current());

        Language.choose("auto", new Locale("ar"));
        assert Language.rtl();
        assert "الإعدادات".equals(Language.t("settings"));

        Language.choose("zh-Hant", Locale.US);
        assert "設定".equals(Language.t("settings"));

        Language.choose("en", Locale.US);
        for (String key : Language.keys()) {
            assert Language.hasAll(key) : "Missing translation for " + key;
            for (String code : Language.CODES) {
                Language.choose(code, Locale.US);
                String value = Language.t(key);
                assert value != null && !value.isEmpty() && !value.equals(key) : code + " " + key;
            }
        }
        Language.choose("ja", Locale.US);
        assert "設定".equals(Language.t("settings"));
        Language.choose("ja-en", Locale.US);
        assert "Settings".equals(Language.t("settings"));
        Language.choose("en", Locale.US);
        assert "Wallpapers added: 3".equals(Language.t("wall.added", 3));
        System.out.println("Language tests passed");
    }
}
