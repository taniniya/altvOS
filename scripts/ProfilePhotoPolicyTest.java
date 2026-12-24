package com.altvos;

public final class ProfilePhotoPolicyTest {
    public static void main(String[] args) {
        assert ProfilePhotoPolicy.acceptSelection(true, "com.google", "user@example.com");
        assert !ProfilePhotoPolicy.acceptSelection(false, "com.google", "user@example.com");
        assert !ProfilePhotoPolicy.acceptSelection(true, "other", "user@example.com");
        assert !ProfilePhotoPolicy.acceptSelection(true, "com.google", null);
        assert !ProfilePhotoPolicy.acceptSelection(true, "com.google", "");
        assert ProfilePhotoPolicy.pictureUrl(null) == null;
        assert ProfilePhotoPolicy.pictureUrl("file:///a") == null;
        assert ProfilePhotoPolicy.pictureUrl("https://") == null;
        assert ProfilePhotoPolicy.pictureUrl("http://lh3.googleusercontent.com/a/x=s64-c")
                .equals("https://lh3.googleusercontent.com/a/x=s192-c");
        assert ProfilePhotoPolicy.pictureUrl("https://lh3.googleusercontent.com/a/photo?x=1&y=2")
                .equals("https://lh3.googleusercontent.com/a/photo=s192-c?x=1&y=2");
        String external = "https://example.com/a.png?x=googleusercontent.com";
        assert ProfilePhotoPolicy.pictureUrl(external).equals(external);
        System.out.println("Profile photo policy tests passed");
    }
}
