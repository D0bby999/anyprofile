# SPDX-License-Identifier: AGPL-3.0-or-later
import os.path

app = defines["app"]  # noqa: F821 (dmgbuild supplies defines)
here = defines["dir"]  # noqa: F821 (this folder, for the background)
name = os.path.basename(app)

format = "UDZO"
files = [app]
symlinks = {"Applications": "/Applications"}
_icon_tauri = os.path.join(app, "Contents", "Resources", "icon.icns")
_icon_legacy = os.path.join(app, "Contents", "Resources", "iconfile.icns")
icon = _icon_tauri if os.path.exists(_icon_tauri) else _icon_legacy
hide_extension = [name]

background = os.path.join(here, "background.png")
window_rect = ((200, 140), (640, 400))
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
icon_size = 128
text_size = 13
arrange_by = None
icon_locations = {name: (170, 190), "Applications": (470, 190)}
