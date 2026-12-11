-- Cache the latest Play Protect status and GSF ID per mobile device so users
-- can view or copy GSF IDs even while the device is stopped.
ALTER TABLE mobile_devices ADD COLUMN play_protect_json TEXT NOT NULL DEFAULT '';
