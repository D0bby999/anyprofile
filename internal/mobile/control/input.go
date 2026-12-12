// SPDX-License-Identifier: AGPL-3.0-or-later

package control

import (
	"context"
	_ "embed"
	"encoding/base64"
	"encoding/binary"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/D0bby999/anyprofile/internal/apperr"
)

//go:generate ../../../tools/anyprofile-input/build.sh
//go:embed field_input.dex
var fieldInput []byte

// Only the helper goes to disk. Field contents stay on stdin, outside argv and the shell parser.
const fieldCommand = `set -e
dir=$(mktemp -d /data/local/tmp/anyprofile-input.XXXXXXXX)
trap 'rm -rf "$dir"' EXIT
IFS= read -r dex
printf %s "$dex" | base64 -d > "$dir/input.dex"
chmod 400 "$dir/input.dex"
CLASSPATH="$dir/input.dex" app_process / com.anyprofile.input.FieldInput`

func (d *Device) Type(ctx context.Context, ref, text string, submit bool) error {
	return d.TypeText(ctx, ref, text, false, submit)
}

func (d *Device) TypeText(ctx context.Context, ref, text string, clear, submit bool) error {
	if !utf8.ValidString(text) || len(text) > 65536 {
		return apperr.New("mobile_text", "enter valid UTF-8 text up to 65536 bytes")
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	d.wake(ctx)
	start := time.Now()
	defer d.note(start)
	if ref != "" {
		if err := d.Tap(ctx, ref, 0, 0); err != nil {
			return err
		}
	}
	payload := base64.StdEncoding.AppendEncode(nil, fieldInput)
	payload = append(payload, '\n', 0)
	if clear {
		payload[len(payload)-1] = 1
	}
	payload = binary.BigEndian.AppendUint32(payload, uint32(len(text)))
	payload = append(payload, text...)
	ctx, cancel := context.WithTimeout(ctx, cmdTimout)
	defer cancel()
	out, err := d.ADB.ShellWithInput(ctx, fieldCommand, payload)
	if ctx.Err() != nil {
		return ctx.Err()
	}
	if err != nil {
		return apperr.New("mobile_input", "Android input failed; check the field before retrying")
	}
	switch strings.TrimSpace(string(out)) {
	case "ok":
		if submit {
			return d.PressKey(ctx, "enter")
		}
		return nil
	case "protected":
		return apperr.New("mobile_input_protected", "enter sensitive information directly on the device")
	case "focus":
		return apperr.New("mobile_input_focus", "focus an editable field before typing")
	case "selection":
		return apperr.New("mobile_input_selection", "cannot read the cursor position; use clear only to replace the entire field")
	default:
		return apperr.New("mobile_input_unsupported", "Android could not confirm input; check the field and type directly on the device")
	}
}
