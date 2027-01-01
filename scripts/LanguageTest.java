package com.altvos;

import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public final class LanguageTest {
    private static final Pattern FORMAT_SPEC = Pattern.compile("%(?:\\d+\\$)?[-#+ 0,(]*\\d*(?:\\.\\d+)?[a-zA-Z%]");

    private static List<String> formatSpecs(String value) {
        List<String> specs = new ArrayList<>();
        Matcher matcher = FORMAT_SPEC.matcher(value);
        while (matcher.find()) {
            String token = matcher.group();
            if (!"%%".equals(token)) specs.add(token);
        }
        return specs;
    }

    public static void main(String[] args) throws Exception {
        // Japanese and Japanese-English precede the Russian, English, Spanish, Turkish, Chinese, and Arabic catalogs.
        assert "ja".equals(Language.CODES[0]);
        assert "ja-en".equals(Language.CODES[1]);
        assert "Русский".equals(Language.NATIVES[2]);
        assert "English".equals(Language.NATIVES[3]);
        assert Language.CODES.length == 9;
        assert Language.CODES.length == Language.NATIVES.length;

        // Resolution across all supported locales and variants.
        assert "en".equals(Language.resolve(Locale.US));
        assert "ru".equals(Language.resolve(new Locale("ru", "RU")));
        assert "es".equals(Language.resolve(new Locale("es", "ES")));
        assert "es".equals(Language.resolve(new Locale("es", "MX")));
        assert "es".equals(Language.resolve(new Locale("es", "419")));
        assert "tr".equals(Language.resolve(new Locale("tr", "TR")));
        assert "tr".equals(Language.resolve(new Locale("tr")));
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
        assert "ja".equals(Language.codeAt(1));
        assert "ja-en".equals(Language.codeAt(2));
        assert "ar".equals(Language.codeAt(Language.CODES.length));
        assert Language.indexOf("zh-Hant") == 8;
        assert Language.indexOf("es") == 5;
        assert Language.indexOf("tr") == 6;
        assert "日本語".equals(Language.nativeName("ja"));

        // Memory discipline: Language must hold at most one active HashMap field.
        int mapFields = 0;
        for (Field field : Language.class.getDeclaredFields()) {
            if (HashMap.class.isAssignableFrom(field.getType())) mapFields++;
        }
        assert mapFields == 1 : "Expected single active HashMap field, found " + mapFields;

        Language.load(null, new Locale("ru"));
        assert Language.AUTO.equals(Language.preference());
        assert "ru".equals(Language.current());
        assert "ru".equals(Language.activeTableCode());
        assert "Настройки".equals(Language.t("settings"));
        assert "Как на устройстве · Русский".equals(Language.displayName());
        assert !Language.rtl();

        Language.load("auto", Locale.US);
        assert "Settings".equals(Language.t("settings"));
        assert "Same as device · English".equals(Language.displayName());
        assert "en".equals(Language.activeTableCode());

        Language.load("auto", new Locale("es", "ES"));
        assert "Del dispositivo · Español".equals(Language.displayName());

        Language.load("auto", new Locale("tr", "TR"));
        assert "Cihazla aynı · Türkçe".equals(Language.displayName());

        Language.choose("es", Locale.US);
        assert "es".equals(Language.current());
        assert "es".equals(Language.activeTableCode());
        assert "Ajustes".equals(Language.t("settings"));
        assert "es".equals(Language.locale().getLanguage());
        assert !Language.rtl();
        assert "Fondos añadidos: 3".equals(Language.t("wall.added", 3));
        assert "30 %".equals(Language.t("percent", 30));

        Language.choose("tr", Locale.US);
        assert "tr".equals(Language.current());
        assert "tr".equals(Language.activeTableCode());
        assert "Ayarlar".equals(Language.t("settings"));
        assert "tr".equals(Language.locale().getLanguage());
        assert !Language.rtl();
        assert "Eklenen duvar kağıdı: 3".equals(Language.t("wall.added", 3));
        assert "%30".equals(Language.t("percent", 30));
        assert "altvOS 0.6.0 indiriliyor · %42".equals(Language.t("update.downloading", "0.6.0", 42));

        Language.choose("zh-Hans", Locale.US);
        assert "设置".equals(Language.t("settings"));
        Language.refresh(new Locale("ar"));
        assert "zh-Hans".equals(Language.current());

        Language.choose("auto", new Locale("ar"));
        assert Language.rtl();
        assert "الإعدادات".equals(Language.t("settings"));

        Language.choose("zh-Hant", Locale.US);
        assert "設定".equals(Language.t("settings"));

        // Exact key parity and format specifier parity across all supported languages.
        HashMap<String, String> enTable = Language.tableForTest("en");
        for (String code : Language.CODES) {
            HashMap<String, String> map = Language.tableForTest(code);
            assert map.size() == enTable.size()
                    : code + " key count mismatch: " + map.size() + " vs " + enTable.size();
            for (String key : enTable.keySet()) {
                assert map.containsKey(key) : "Missing key " + key + " in " + code;
                String value = map.get(key);
                assert value != null && !value.isEmpty() && !value.equals(key) : code + " " + key;
                List<String> enSpecs = formatSpecs(enTable.get(key));
                List<String> curSpecs = formatSpecs(value);
                assert enSpecs.equals(curSpecs)
                        : "Format mismatch for " + code + " " + key + ": " + curSpecs + " vs " + enSpecs;
            }
        }
        Language.choose("ja", Locale.US);
        assert "設定".equals(Language.t("settings"));
        Language.choose("ja-en", Locale.US);
        assert "Settings".equals(Language.t("settings"));

        // Exercise String.format on every key that contains format placeholders across all languages.
        for (String code : Language.CODES) {
            Language.choose(code, Locale.US);
            for (String key : enTable.keySet()) {
                List<String> specs = formatSpecs(enTable.get(key));
                if (specs.isEmpty()) continue;
                Object[] sample = new Object[specs.size()];
                for (int i = 0; i < specs.size(); i++) {
                    String spec = specs.get(i);
                    if (spec.endsWith("d")) sample[i] = 15;
                    else if (spec.endsWith("f")) sample[i] = 59.94f;
                    else sample[i] = "2";
                }
                String formatted = Language.t(key, sample);
                assert formatted != null && !formatted.isEmpty() : code + " format failed for " + key;
            }
        }
        Language.choose("en", Locale.US);
        assert "Wallpapers added: 3".equals(Language.t("wall.added", 3));
        System.out.println("Language tests passed (" + Language.CODES.length + " languages, " + enTable.size() + " keys)");
    }
}
