// SPDX-License-Identifier: AGPL-3.0-or-later

package com.anyprofile.input;

import android.app.UiAutomation;
import android.os.Build;
import android.os.Bundle;
import android.os.HandlerThread;
import android.os.Looper;
import android.view.accessibility.AccessibilityNodeInfo;
import java.io.DataInputStream;
import java.nio.charset.StandardCharsets;

public final class FieldInput {
    public static void main(String[] args) {
        String status = "unavailable";
        try {
            DataInputStream in = new DataInputStream(System.in);
            boolean clear = in.readBoolean();
            int size = in.readInt();
            if (size < 0 || size > 65536) throw new IllegalArgumentException();
            byte[] data = new byte[size];
            in.readFully(data);
            status = type(new String(data, StandardCharsets.UTF_8), clear);
        } catch (Exception ignored) {
            // Never relay framework exceptions containing field values.
        }
        System.out.println(status);
        System.exit(0);
    }

    @SuppressWarnings("deprecation")
    private static String type(String text, boolean clear) throws Exception {
        Looper.prepareMainLooper();
        HandlerThread thread = new HandlerThread("FieldInput");
        thread.start();
        // Android's shell UI automation connection is not part of the public SDK.
        Object connection = Class.forName("android.app.UiAutomationConnection").getConstructor().newInstance();
        UiAutomation ui = UiAutomation.class.getConstructor(Looper.class,
                Class.forName("android.app.IUiAutomationConnection")).newInstance(thread.getLooper(), connection);
        UiAutomation.class.getMethod("connect", int.class).invoke(ui, UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        try {
            AccessibilityNodeInfo field = ui.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
            for (int i = 0; field == null && i < 6; i++) {
                Thread.sleep(50);
                field = ui.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
            }
            if (field == null || !field.isFocused() || !field.isEditable() || !field.isEnabled()) return "focus";
            if (field.isPassword() || (Build.VERSION.SDK_INT >= 34 && field.isAccessibilityDataSensitive())) return "protected";
            int cursor = text.length();
            if (!clear && !field.isShowingHintText() && field.getText() != null) {
                String old = field.getText().toString();
                int start = field.getTextSelectionStart(), end = field.getTextSelectionEnd();
                if (!old.isEmpty()) {
                    if (start < 0 || end < 0 || Math.max(start, end) > old.length()) return "selection";
                    cursor += Math.min(start, end);
                    text = old.substring(0, Math.min(start, end)) + text + old.substring(Math.max(start, end));
                }
            }
            Bundle params = new Bundle();
            params.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text);
            if (!field.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, params)) return "unsupported";
            if (!field.refresh() || !field.isFocused()) return "unconfirmed";
            CharSequence result = field.isShowingHintText() ? null : field.getText();
            if (!text.contentEquals(result == null ? "" : result)) return "unconfirmed";
            if (cursor != text.length()) {
                Bundle selection = new Bundle();
                selection.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, cursor);
                selection.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, cursor);
                if (!field.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, selection)) return "unconfirmed";
            }
            return "ok";
        } finally {
            UiAutomation.class.getMethod("disconnect").invoke(ui);
        }
    }
}
