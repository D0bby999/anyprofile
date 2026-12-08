// SPDX-License-Identifier: AGPL-3.0-or-later

package mobile

import "regexp"

var (
	tzRe     = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9_+\-]*(/[A-Za-z0-9_+\-]+)*$`)
	localeRe = regexp.MustCompile(`^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$`)
	pkgRe    = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z0-9_]+)+$`)
)

func ValidTimezone(s string) bool { return tzRe.MatchString(s) }

func ValidLocale(s string) bool { return localeRe.MatchString(s) }

func ValidPackage(s string) bool { return pkgRe.MatchString(s) }
