// SPDX-License-Identifier: AGPL-3.0-or-later

package fury

import "errors"

func clone(string, string) error { return errors.New("no file clone on Windows") }
