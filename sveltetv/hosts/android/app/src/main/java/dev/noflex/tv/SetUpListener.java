// SPDX-License-Identifier: AGPL-3.0-only
//
// How the viewer's phone finds this TV and sets it up: a DNS-SD service, `_noflex-tv._tcp`,
// and one HTTP endpoint behind it, `POST /setup` with `{server, code, from}`. The page
// decides what to do with it (src/lib/setUp.svelte.ts); this only carries the request in and the
// answer out, holding the connection until the page has one.

package dev.noflex.tv;

import android.content.Context;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.util.Log;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import org.json.JSONException;
import org.json.JSONObject;

final class SetUpListener {
    static final String SERVICE_TYPE = "_noflex-tv._tcp";
    private static final String TAG = "NoFlexSetUp";
    private static final int MAX_BODY = 8 * 1024;
    // The page connects to the server and signs in before it answers.
    private static final long ANSWER_SECONDS = 40;

    /** Hands a request's body to the page, which answers through {@link #answer}. */
    interface Page {
        void receive(int id, String body);
    }

    private static final class Pending {
        final CountDownLatch done = new CountDownLatch(1);
        volatile String answer;
    }

    private final NsdManager nsd;
    private final Page page;
    private final Map<Integer, Pending> pending = new ConcurrentHashMap<>();
    private final AtomicInteger ids = new AtomicInteger();
    // One at a time: a second phone waits for nothing, it's told so.
    private final AtomicBoolean busy = new AtomicBoolean();
    private ServerSocket socket;
    private NsdManager.RegistrationListener registration;

    SetUpListener(Context context, Page page) {
        this.nsd = (NsdManager) context.getSystemService(Context.NSD_SERVICE);
        this.page = page;
    }

    boolean running() {
        return socket != null;
    }

    /** Listens on a port of the system's choosing and announces it, named as the TV is in the viewer's device list. */
    void start(String client, String device) {
        if (socket != null) return;
        try {
            socket = new ServerSocket(0);
        } catch (IOException cause) {
            Log.w(TAG, "can't listen", cause);
            return;
        }
        ServerSocket listening = socket;
        Thread accept = new Thread(() -> {
            while (!listening.isClosed()) {
                try {
                    Socket connection = listening.accept();
                    new Thread(() -> serve(connection), "noflex-setup-request").start();
                } catch (IOException closed) {
                    return;
                }
            }
        }, "noflex-setup");
        accept.setDaemon(true);
        accept.start();

        NsdServiceInfo info = new NsdServiceInfo();
        info.setServiceName(device);
        info.setServiceType(SERVICE_TYPE);
        info.setPort(listening.getLocalPort());
        info.setAttribute("v", "1");
        info.setAttribute("client", client);
        info.setAttribute("device", device);
        registration = new NsdManager.RegistrationListener() {
            @Override public void onServiceRegistered(NsdServiceInfo service) { Log.i(TAG, "announced as " + service.getServiceName()); }
            @Override public void onRegistrationFailed(NsdServiceInfo service, int error) { Log.w(TAG, "announcing failed: " + error); }
            @Override public void onServiceUnregistered(NsdServiceInfo service) { }
            @Override public void onUnregistrationFailed(NsdServiceInfo service, int error) { }
        };
        nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, registration);
    }

    /** Stops announcing and taking new requests. One already in flight still gets its answer. */
    void stop() {
        if (registration != null) {
            try {
                nsd.unregisterService(registration);
            } catch (IllegalArgumentException notRegistered) {
                // It failed to register in the first place.
            }
            registration = null;
        }
        if (socket != null) {
            try {
                socket.close();
            } catch (IOException ignored) {
                // Closing is all that was wanted.
            }
            socket = null;
        }
    }

    /** The page's answer to request `id`: `{"ok":true}` or `{"error":"…"}`. */
    void answer(int id, String json) {
        Pending request = pending.get(id);
        if (request == null) return;
        request.answer = json;
        request.done.countDown();
    }

    private void serve(Socket connection) {
        try (Socket open = connection) {
            open.setSoTimeout(10_000);
            InputStream in = open.getInputStream();
            OutputStream out = open.getOutputStream();
            String requestLine = readLine(in);
            int length = -1;
            for (String header = readLine(in); header != null && !header.isEmpty(); header = readLine(in)) {
                int colon = header.indexOf(':');
                if (colon > 0 && header.substring(0, colon).trim().equalsIgnoreCase("content-length")) {
                    try {
                        length = Integer.parseInt(header.substring(colon + 1).trim());
                    } catch (NumberFormatException malformed) {
                        length = -1;
                    }
                }
            }
            if (requestLine == null || !requestLine.toUpperCase(Locale.ROOT).startsWith("POST /SETUP ")) {
                respond(out, 404, error("Not here."));
                return;
            }
            if (length < 0 || length > MAX_BODY) {
                respond(out, 400, error("The TV didn’t understand that request."));
                return;
            }
            byte[] body = new byte[length];
            for (int read = 0; read < length; ) {
                int got = in.read(body, read, length - read);
                if (got < 0) return;
                read += got;
            }
            if (!busy.compareAndSet(false, true)) {
                respond(out, 409, error("The TV is already being set up."));
                return;
            }
            try {
                int id = ids.incrementAndGet();
                Pending request = new Pending();
                pending.put(id, request);
                try {
                    page.receive(id, new String(body, StandardCharsets.UTF_8));
                    if (!request.done.await(ANSWER_SECONDS, TimeUnit.SECONDS)) {
                        respond(out, 504, error("The TV took too long to answer."));
                        return;
                    }
                } finally {
                    pending.remove(id);
                }
                boolean ok;
                try {
                    ok = new JSONObject(request.answer).optBoolean("ok");
                } catch (JSONException malformed) {
                    ok = false;
                }
                respond(out, ok ? 200 : 409, request.answer);
            } finally {
                busy.set(false);
            }
        } catch (IOException | InterruptedException dropped) {
            Log.w(TAG, "request dropped", dropped);
        }
    }

    private static String error(String message) {
        try {
            return new JSONObject().put("error", message).toString();
        } catch (JSONException impossible) {
            return "{}";
        }
    }

    private static void respond(OutputStream out, int status, String json) throws IOException {
        byte[] body = json.getBytes(StandardCharsets.UTF_8);
        String reason = status == 200 ? "OK" : status == 404 ? "Not Found" : status == 409 ? "Conflict" : status == 504 ? "Gateway Timeout" : "Bad Request";
        String head = "HTTP/1.1 " + status + " " + reason + "\r\n"
                + "Content-Type: application/json; charset=utf-8\r\n"
                + "Content-Length: " + body.length + "\r\n"
                + "Connection: close\r\n\r\n";
        out.write(head.getBytes(StandardCharsets.ISO_8859_1));
        out.write(body);
        out.flush();
    }

    /** One header line, without its CRLF; null at the end of the stream. Lines past 8 KiB are cut. */
    private static String readLine(InputStream in) throws IOException {
        ByteArrayOutputStream line = new ByteArrayOutputStream();
        for (int b = in.read(); b != -1; b = in.read()) {
            if (b == '\n') {
                String text = line.toString("ISO-8859-1");
                return text.endsWith("\r") ? text.substring(0, text.length() - 1) : text;
            }
            if (line.size() < MAX_BODY) line.write(b);
        }
        return line.size() == 0 ? null : line.toString("ISO-8859-1");
    }
}
