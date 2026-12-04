// SPDX-License-Identifier: AGPL-3.0-or-later

package com.anyprofile.portal;

import android.accessibilityservice.AccessibilityService;
import android.graphics.Rect;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;

/**
 * Lightweight opt-in AccessibilityService exposing the active window's live
 * in-memory UI tree over loopback TCP (127.0.0.1:18765), forwarded via ADB.
 * Replaces slow `uiautomator dump` (~2000ms) with ~30-80ms RAM reads even on
 * moving video/game screens. Disabled by default until opted in per device.
 */
public class PortalAccessibilityService extends AccessibilityService {
    public static final int PORT = 18765;
    private volatile boolean running = false;
    private ServerSocket server;

    @Override
    protected void onServiceConnected() {
        super.onServiceConnected();
        startServer();
    }

    @Override
    public void onAccessibilityEvent(AccessibilityEvent event) {
        // Pull-on-demand via GET /tree; no background event spam.
    }

    @Override
    public void onInterrupt() {
        stopServer();
    }

    @Override
    public void onDestroy() {
        stopServer();
        super.onDestroy();
    }

    private synchronized void startServer() {
        if (running) return;
        running = true;
        new Thread(() -> {
            try {
                server = new ServerSocket(PORT, 8, InetAddress.getByName("127.0.0.1"));
                while (running) {
                    Socket sock = server.accept();
                    new Thread(() -> handleClient(sock)).start();
                }
            } catch (Exception ignored) {
            }
        }, "anyprofile-portal-http").start();
    }

    private synchronized void stopServer() {
        running = false;
        if (server != null) {
            try { server.close(); } catch (Exception ignored) {}
            server = null;
        }
    }

    private void handleClient(Socket sock) {
        try (Socket s = sock) {
            s.setSoTimeout(3000);
            BufferedReader in = new BufferedReader(new InputStreamReader(s.getInputStream(), StandardCharsets.UTF_8));
            String reqLine = in.readLine();
            if (reqLine == null) return;
            String body;
            int status = 200;
            if (reqLine.startsWith("GET /health")) {
                body = "{\"ok\":true,\"service\":true}";
            } else if (reqLine.startsWith("GET /tree")) {
                AccessibilityNodeInfo root = getRootInActiveWindow();
                if (root == null) {
                    status = 503;
                    body = "{\"error\":\"no_active_window\"}";
                } else {
                    try {
                        JSONObject tree = serializeNode(root, 0);
                        body = tree.toString();
                    } finally {
                        root.recycle();
                    }
                }
            } else {
                status = 404;
                body = "{\"error\":\"not_found\"}";
            }
            byte[] payload = body.getBytes(StandardCharsets.UTF_8);
            String hdr = "HTTP/1.1 " + status + (status == 200 ? " OK" : " ERR") +
                "\r\nContent-Type: application/json\r\nContent-Length: " + payload.length +
                "\r\nConnection: close\r\n\r\n";
            OutputStream out = s.getOutputStream();
            out.write(hdr.getBytes(StandardCharsets.US_ASCII));
            out.write(payload);
            out.flush();
        } catch (Exception ignored) {
        }
    }

    private static JSONObject serializeNode(AccessibilityNodeInfo n, int depth) throws Exception {
        JSONObject o = new JSONObject();
        Rect r = new Rect();
        n.getBoundsInScreen(r);
        o.put("class", n.getClassName() != null ? n.getClassName().toString() : "");
        o.put("text", n.getText() != null ? n.getText().toString() : "");
        o.put("desc", n.getContentDescription() != null ? n.getContentDescription().toString() : "");
        o.put("id", n.getViewIdResourceName() != null ? n.getViewIdResourceName() : "");
        o.put("x1", r.left);
        o.put("y1", r.top);
        o.put("x2", r.right);
        o.put("y2", r.bottom);
        o.put("enabled", n.isEnabled());
        o.put("clickable", n.isClickable());
        o.put("longClick", n.isLongClickable());
        o.put("scrollable", n.isScrollable());
        o.put("checkable", n.isCheckable());
        o.put("checked", n.isChecked());
        o.put("selected", n.isSelected());
        o.put("focused", n.isFocused());
        o.put("editable", n.isEditable());
        o.put("password", n.isPassword());
        if (depth < 28) {
            int count = n.getChildCount();
            if (count > 0) {
                JSONArray children = new JSONArray();
                for (int i = 0; i < count; i++) {
                    AccessibilityNodeInfo c = n.getChild(i);
                    if (c != null) {
                        try {
                            children.put(serializeNode(c, depth + 1));
                        } finally {
                            c.recycle();
                        }
                    }
                }
                o.put("children", children);
            }
        }
        return o;
    }
}
