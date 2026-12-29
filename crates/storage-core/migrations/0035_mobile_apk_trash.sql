-- SPDX-License-Identifier: AGPL-3.0-or-later
-- Soft-delete timestamp for standalone APK entries so removed apps move to Trash first.
ALTER TABLE mobile_apks ADD COLUMN deleted_at TEXT NOT NULL DEFAULT '';
