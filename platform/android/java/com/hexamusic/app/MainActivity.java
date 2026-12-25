package com.hexamusic.app;

import android.Manifest;
import android.app.Activity;
import android.app.NativeActivity;
import android.content.ClipData;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Insets;
import android.graphics.PixelFormat;
import android.media.midi.MidiDevice;
import android.media.midi.MidiDeviceInfo;
import android.media.midi.MidiManager;
import android.media.midi.MidiOutputPort;
import android.media.midi.MidiReceiver;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.OpenableColumns;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** The parts of Android that need Java. The program itself is in Rust; see src/platform/android.rs. */
public class MainActivity extends NativeActivity {
    static {
        System.loadLibrary("hexamusic_android");
    }

    private static final int PICK = 1000, SAVE = 1, MIC = 2;
    private static final int FILES = 0, TOAST = 1, ERROR = 2, ALLOWED = 3, INSETS = 4, NOTE = 5, NAMES = 6, HIDDEN = 7;

    /** Tell the program something. Any thread. */
    private static native void event(int kind, int n, String text);

    private final Handler main = new Handler(Looper.getMainLooper());
    private File delivering;

    @Override
    protected void onCreate(Bundle state) {
        delete(new File(getCacheDir(), "import"));
        super.onCreate(state);
        getWindow().setFormat(PixelFormat.RGBA_8888); // NativeActivity asks for 16-bit colour
        View root = getWindow().getDecorView();
        root.setOnApplyWindowInsetsListener((v, w) -> {
            int[] i;
            if (Build.VERSION.SDK_INT >= 30) {
                Insets s = w.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                i = new int[] {s.left, s.top, s.right, s.bottom};
            } else {
                i = new int[] {w.getSystemWindowInsetLeft(), w.getSystemWindowInsetTop(), w.getSystemWindowInsetRight(), w.getSystemWindowInsetBottom()};
            }
            event(INSETS, 0, i[0] + "," + i[1] + "," + i[2] + "," + i[3]);
            return v.onApplyWindowInsets(w);
        });
    }

    @Override
    protected void onStart() {
        super.onStart();
        event(HIDDEN, 0, "");
    }

    @Override
    protected void onStop() {
        event(HIDDEN, 1, "");
        super.onStop();
    }

    /** Requests from the program. Called on its own thread. */
    public void call(String op, String a, String b, int n) {
        main.post(() -> {
            try {
                switch (op) {
                    case "pick": pick(a.equals("many"), n); break;
                    case "deliver": deliver(new File(a), b); break;
                    case "mic": mic(); break;
                    case "midi": midi(); break;
                    case "leave": moveTaskToBack(true); break;
                    case "awake":
                        if (n == 1) getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                        else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                        break;
                    default: break;
                }
            } catch (Exception e) {
                event(ERROR, 0, "Android: " + e.getMessage());
            }
        });
    }

    // --------------------------------------------------------------- files

    private void pick(boolean many, int id) {
        // The file types the program reads have no common description, so everything is offered.
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
        startActivityForResult(i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, many), PICK + id);
    }

    private void deliver(File file, String name) {
        delivering = file;
        String type = name.endsWith(".wav") ? "audio/wav" : name.endsWith(".mp3") ? "audio/mpeg" : name.endsWith(".mid") ? "audio/midi" : name.endsWith(".zip") ? "application/zip" : "application/octet-stream";
        Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(type);
        startActivityForResult(i.putExtra(Intent.EXTRA_TITLE, name), SAVE);
    }

    @Override
    protected void onActivityResult(int code, int result, Intent data) {
        if (result != Activity.RESULT_OK || data == null) return;
        if (code == SAVE) {
            Uri to = data.getData();
            File from = delivering;
            new Thread(() -> {
                try (InputStream in = new FileInputStream(from); OutputStream out = getContentResolver().openOutputStream(to, "wt")) {
                    copy(in, out);
                    event(TOAST, 0, "Saved " + name(to));
                } catch (Exception e) {
                    event(ERROR, 0, "Cannot write file: " + e.getMessage());
                }
                from.delete();
            }).start();
        } else if (code >= PICK) {
            List<Uri> uris = new ArrayList<>();
            ClipData c = data.getClipData();
            for (int i = 0; c != null && i < c.getItemCount(); i++) uris.add(c.getItemAt(i).getUri());
            if (uris.isEmpty() && data.getData() != null) uris.add(data.getData());
            new Thread(() -> {
                // Rust reads plain files, so copy what was chosen to a place of our own.
                StringBuilder paths = new StringBuilder();
                for (Uri u : uris) {
                    File dir = new File(getCacheDir(), "import/" + System.nanoTime());
                    dir.mkdirs();
                    File f = new File(dir, name(u));
                    try (InputStream in = getContentResolver().openInputStream(u); OutputStream out = new FileOutputStream(f)) {
                        copy(in, out);
                        paths.append(f.getPath()).append('\n');
                    } catch (Exception e) {
                        event(ERROR, 0, name(u) + ": " + e.getMessage());
                    }
                }
                event(FILES, code - PICK, paths.toString());
            }).start();
        }
    }

    private String name(Uri u) {
        String n = null;
        try (Cursor c = getContentResolver().query(u, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) n = c.getString(0);
        } catch (Exception e) {
            // Fall through to a plain name.
        }
        return n == null ? "file" : n.replaceAll("[/\\\\\\n\\r]", "_");
    }

    private static void copy(InputStream in, OutputStream out) throws IOException {
        byte[] b = new byte[1 << 16];
        for (int n; (n = in.read(b)) > 0; ) out.write(b, 0, n);
    }

    private static void delete(File f) {
        File[] list = f.listFiles();
        if (list != null) for (File x : list) delete(x);
        f.delete();
    }

    // ---------------------------------------------------------- microphone

    private void mic() {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) event(ALLOWED, 1, "");
        else requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, MIC);
    }

    @Override
    public void onRequestPermissionsResult(int code, String[] names, int[] results) {
        if (code == MIC) event(ALLOWED, results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED ? 1 : 0, "");
    }

    // ---------------------------------------------------------------- MIDI

    private final Map<Integer, MidiDevice> keyboards = new LinkedHashMap<>();
    private final Map<Integer, String> names = new LinkedHashMap<>();
    private boolean listening;

    private void midi() {
        MidiManager m = getSystemService(MidiManager.class);
        if (m == null || listening) {
            tellNames();
            return;
        }
        listening = true;
        m.registerDeviceCallback(new MidiManager.DeviceCallback() {
            @Override
            public void onDeviceAdded(MidiDeviceInfo d) {
                connect(m, d);
            }

            @Override
            public void onDeviceRemoved(MidiDeviceInfo d) {
                MidiDevice old = keyboards.remove(d.getId());
                names.remove(d.getId());
                try {
                    if (old != null) old.close();
                } catch (IOException e) {
                    // It is gone already.
                }
                tellNames();
            }
        }, main);
        for (MidiDeviceInfo d : m.getDevices()) connect(m, d);
    }

    private void connect(MidiManager m, MidiDeviceInfo info) {
        // What a keyboard sends comes out of its output ports.
        if (info.getOutputPortCount() == 0 || names.containsKey(info.getId())) return;
        String name = info.getProperties().getString(MidiDeviceInfo.PROPERTY_NAME);
        names.put(info.getId(), name == null ? "MIDI keyboard" : name);
        m.openDevice(info, device -> {
            if (device == null) {
                names.remove(info.getId());
                return;
            }
            keyboards.put(info.getId(), device);
            for (int i = 0; i < info.getOutputPortCount(); i++) {
                MidiOutputPort port = device.openOutputPort(i);
                if (port != null) port.connect(new Notes());
            }
            tellNames();
        }, main);
    }

    private void tellNames() {
        event(NAMES, 0, String.join("\n", names.values()));
    }

    /** Picks notes out of a MIDI byte stream, which may split and shorten messages. */
    private static class Notes extends MidiReceiver {
        private int status, first = -1;

        @Override
        public void onSend(byte[] data, int offset, int count, long time) {
            for (int i = offset; i < offset + count; i++) {
                int b = data[i] & 0xFF;
                if (b >= 0xF8) continue; // clock and such may come in between
                if (b >= 0x80) {
                    status = b;
                    first = -1;
                } else if ((status & 0xE0) == 0x80) {
                    if (first < 0) {
                        first = b;
                    } else {
                        event(NOTE, status | first << 8 | b << 16, "");
                        first = -1;
                    }
                }
            }
        }
    }
}
