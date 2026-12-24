package com.altvos;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.util.Arrays;

public final class ShelfTest {
    private static Shelf.Card card(String title, String path) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        try (DataOutputStream out = new DataOutputStream(bytes)) {
            out.writeUTF(title);
            out.writeUTF("app://" + title);
            out.writeUTF("");
            out.writeUTF(path);
            out.writeUTF("2");
            out.writeUTF("7");
            out.writeBoolean(false);
            out.writeFloat(-1);
        }
        return new Shelf.Card(new DataInputStream(new ByteArrayInputStream(bytes.toByteArray())));
    }

    public static void main(String[] args) throws IOException {
        Language.load("en", java.util.Locale.US);
        Shelf.Card original = card("show", "content://art/1");
        ByteArrayOutputStream saved = new ByteArrayOutputStream();
        original.write(new DataOutputStream(saved));
        Language.choose("ru", java.util.Locale.US);
        Shelf.Card restored = new Shelf.Card(new DataInputStream(new ByteArrayInputStream(saved.toByteArray())));
        assert !original.detail.equals(restored.detail);
        assert restored.detail.equals(Language.t("shelf.season_episode", "2", "7"));
        Shelf.Card[] cards = new Shelf.Card[8];
        for (int i = 0; i < cards.length; i++) cards[i] = card("row" + i, "content://art/" + i);
        for (int n = 0; n <= 8; n++) {
            if (!Shelf.initialPosters(Arrays.copyOf(cards, n))
                    .equals(Arrays.asList(cards).subList(0, Math.min(n, 4))))
                throw new AssertionError("Wrong initial window for " + n);
        }
        cards[1] = card("different", cards[0].poster);
        cards[2] = card("missing", "");
        if (!Shelf.initialPosters(cards).equals(Arrays.asList(cards[0], cards[3])))
            throw new AssertionError("Duplicate or missing URI scheduled");
        if (!"app://different".equals(cards[1].link) || !cards[0].poster.equals(cards[1].poster))
            throw new AssertionError("Per-card data changed");
    }
}
