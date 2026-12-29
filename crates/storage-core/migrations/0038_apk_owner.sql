-- SPDX-License-Identifier: AGPL-3.0-or-later
-- Legacy notes were editable, so they cannot authorize deleting an existing device.
ALTER TABLE mobile_devices ADD COLUMN apk_package TEXT REFERENCES mobile_apks(package) ON DELETE RESTRICT;
