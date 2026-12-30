package com.altvos;

import android.graphics.Bitmap;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;

import static android.opengl.GLES20.*;

// One disposable, screen-sized frame. The GL context is destroyed on Stop.
// Restore it before drawing the Dock without decoding the original again.
final class WallpaperFrame {
    private final File current;
    private final boolean rgba;
    private static final int ROWS = 64;
    private ByteBuffer strip;

    WallpaperFrame(File dir) {
        this(dir, "wall-frame-565", false);
    }

    WallpaperFrame(File dir, String name, boolean rgba) {
        this.current = new File(dir, name);
        this.rgba = rgba;
    }

    private int bytesPerPixel() {
        return rgba ? 4 : 2;
    }

    private int bytes(int width) {
        return width * (width * 9 / 16) * bytesPerPixel();
    }

    private void write(FileChannel channel, Bitmap image) throws IOException {
        int width = image.getWidth();
        int height = image.getHeight();
        Bitmap.Config config = image.getConfig();
        if (config != Bitmap.Config.RGB_565 && config != Bitmap.Config.ARGB_8888)
            throw new IOException("Unexpected wallpaper format: " + config);
        // Stream in 32-row strips instead of channel.map(), which retains a
        // full-frame MappedByteBuffer mapping on Android until GC finalization.
        int stripRows = Math.min(height, 32);
        int bpp = bytesPerPixel();
        int[] pixels = new int[width * stripRows];
        ByteBuffer buf = ByteBuffer.allocate(width * stripRows * bpp);
        for (int y = 0; y < height; y += stripRows) {
            int rows = Math.min(stripRows, height - y);
            image.getPixels(pixels, 0, width, 0, y, width, rows);
            buf.clear();
            int count = width * rows;
            if (rgba) {
                for (int i = 0; i < count; i++) {
                    int c = pixels[i];
                    buf.put((byte) ((c >> 16) & 0xFF));
                    buf.put((byte) ((c >> 8) & 0xFF));
                    buf.put((byte) (c & 0xFF));
                    buf.put((byte) ((c >>> 24) & 0xFF));
                }
            } else {
                for (int i = 0; i < count; i++) {
                    int c = pixels[i];
                    int px = (((c >> 16) & 0xF8) << 8)
                            | (((c >> 8) & 0xFC) << 3)
                            | ((c & 0xF8) >>> 3);
                    buf.put((byte) (px & 0xFF));
                    buf.put((byte) ((px >> 8) & 0xFF));
                }
            }
            buf.flip();
            while (buf.hasRemaining()) channel.write(buf);
        }
    }

    // Only the decode worker writes. Publish by rename after the generation check.
    File prepare(Bitmap image, Bitmap soft, String key) {
        File tmp = null;
        try {
            tmp = File.createTempFile("wall-frame-", ".part", current.getParentFile());
            try (RandomAccessFile file = new RandomAccessFile(tmp, "rw")) {
                file.writeUTF(key);
                write(file.getChannel(), image);
                if (soft != null) write(file.getChannel(), soft);
            }
            return tmp;
        } catch (IOException | RuntimeException | OutOfMemoryError unavailable) {
            if (tmp != null) tmp.delete();
            return null;
        }
    }

    void publish(File tmp) {
        if (tmp == null || !tmp.renameTo(current)) {
            current.delete();
            if (tmp != null) tmp.delete();
        }
    }

    // Keep only a small reusable upload buffer, even after repeated Home presses.
    private void upload(FileChannel channel, int texture, int width) throws IOException {
        int height = width * 9 / 16;
        int bpp = bytesPerPixel();
        int capacity = Math.min(height, ROWS) * width * bpp;
        if (strip == null || strip.capacity() < capacity) strip = ByteBuffer.allocateDirect(capacity);
        int glFormat = rgba ? GL_RGBA : GL_RGB;
        int glType = rgba ? GL_UNSIGNED_BYTE : GL_UNSIGNED_SHORT_5_6_5;
        glBindTexture(GL_TEXTURE_2D, texture);
        glTexImage2D(GL_TEXTURE_2D, 0, glFormat, width, height, 0, glFormat, glType, null);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        for (int y = 0; y < height; y += ROWS) {
            int rows = Math.min(ROWS, height - y);
            strip.clear();
            strip.limit(rows * width * bpp);
            while (strip.hasRemaining()) if (channel.read(strip) <= 0) throw new EOFException();
            strip.flip();
            glTexSubImage2D(GL_TEXTURE_2D, 0, 0, y, width, rows, glFormat, glType, strip);
        }
    }

    // Drop the reusable direct upload buffer once idle/paused.
    void trimBuffer() {
        strip = null;
    }

    boolean restore(String key, int width, int art, int soft) {
        try (RandomAccessFile file = new RandomAccessFile(current, "r")) {
            if (!key.equals(file.readUTF()) || file.length() - file.getFilePointer()
                    != bytes(width) + (soft == 0 ? 0 : bytes(64))) return false;
            int[] binding = new int[1];
            glGetIntegerv(GL_TEXTURE_BINDING_2D, binding, 0);
            try {
                upload(file.getChannel(), art, width);
                if (soft != 0) upload(file.getChannel(), soft, 64);
                return true;
            } finally {
                glBindTexture(GL_TEXTURE_2D, binding[0]);
                strip = null;
            }
        } catch (IOException | RuntimeException | OutOfMemoryError unavailable) {
            strip = null;
            return false;
        }
    }
}
