// SPDX-License-Identifier: AGPL-3.0-or-later

package vm

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"strings"
)

type Identity struct {
	Template     string `json:"template"`
	Model        string `json:"model"`
	Brand        string `json:"brand"`
	Manufacturer string `json:"manufacturer"`
	Device       string `json:"device"`
	Product      string `json:"product"`
	Board        string `json:"board"`
	Platform     string `json:"platform"`
	Hardware     string `json:"hardware"`
	Baseband     string `json:"baseband"`
	Fingerprint  string `json:"fingerprint"`
	BuildID      string `json:"buildId"`
	Incremental  string `json:"incremental"`
	SecurityDate string `json:"securityDate"`
	MIDR         string `json:"midr"`
	Serial       string `json:"serial"`
	IMEI         string `json:"imei"`
	TAC          string `json:"tac"`
	GLVendor     string `json:"glVendor"`
	GLRenderer   string `json:"glRenderer"`
}

type Carrier struct {
	Alpha        string
	Numeric      string
	ISO          string
	CallingCode  string
	MobilePrefix string
	NSNLen       int
}

type SIMProfile struct {
	PLMN     string
	Operator string
	IMSI     string
	ICCID    string
	MSISDN   string
	IMEI     string
}

func (s SIMProfile) ControlCommand() string {
	return fmt.Sprintf("sim %s %s %s %s %s %s", s.PLMN, s.IMSI, s.ICCID, s.MSISDN, s.IMEI, s.Operator)
}

var identityTemplates = []Identity{
	{
		Template:     "pixel8",
		Model:        "Pixel 8",
		Brand:        "google",
		Manufacturer: "Google",
		Device:       "shiba",
		Product:      "shiba",
		Board:        "shiba",
		Hardware:     "shiba",
		Fingerprint:  "google/shiba/shiba:16/BP2A.250605.031.A2/13578691:user/release-keys",
		BuildID:      "BP2A.250605.031.A2",
		Incremental:  "13578691",
		SecurityDate: "2025-06-05",
		MIDR:         "0x411fd410",
		TAC:          "35391811",
		GLVendor:     "ARM",
		GLRenderer:   "Mali-G715",
	},
	{
		Template:     "pixel9",
		Model:        "Pixel 9",
		Brand:        "google",
		Manufacturer: "Google",
		Device:       "tokay",
		Product:      "tokay",
		Board:        "tokay",
		Hardware:     "tokay",
		Fingerprint:  "google/tokay/tokay:16/BP2A.250605.031.A2/13578691:user/release-keys",
		BuildID:      "BP2A.250605.031.A2",
		Incremental:  "13578691",
		SecurityDate: "2025-06-05",
		MIDR:         "0x411fd410",
		TAC:          "35482912",
		GLVendor:     "ARM",
		GLRenderer:   "Mali-G715",
	},
	{
		Template:     "s24",
		Model:        "SM-S921B",
		Brand:        "samsung",
		Manufacturer: "samsung",
		Device:       "e1s",
		Product:      "e1sxxx",
		Board:        "s5e9945",
		Hardware:     "s5e9945",
		Fingerprint:  "samsung/e1sxxx/e1s:15/AP3A.240905.015.A2/S921BXXU4BYD9:user/release-keys",
		BuildID:      "AP3A.240905.015.A2",
		Incremental:  "S921BXXU4BYD9",
		SecurityDate: "2025-05-01",
		MIDR:         "0x411fd410",
		TAC:          "35046981",
		GLVendor:     "Qualcomm",
		GLRenderer:   "Adreno (TM) 750",
	},
	{
		Template:     "oneplus12",
		Model:        "CPH2581",
		Brand:        "OnePlus",
		Manufacturer: "OnePlus",
		Device:       "OP5929L1",
		Product:      "CPH2581EEA",
		Board:        "pineapple",
		Hardware:     "qcom",
		Fingerprint:  "OnePlus/CPH2581EEA/OP5929L1:15/AP3A.240617.008/U.1b7f23a_1-1:user/release-keys",
		BuildID:      "AP3A.240617.008",
		Incremental:  "U.1b7f23a_1-1",
		SecurityDate: "2025-05-01",
		MIDR:         "0x411fd410",
		TAC:          "86492106",
		GLVendor:     "Qualcomm",
		GLRenderer:   "Adreno (TM) 750",
	},
	{
		Template:     "s24ultra",
		Model:        "SM-S928B",
		Brand:        "samsung",
		Manufacturer: "samsung",
		Device:       "e3q",
		Product:      "e3qxxx",
		Board:        "pineapple",
		Hardware:     "qcom",
		Fingerprint:  "samsung/e3qxxx/e3q:15/AP3A.240905.015.A2/S928BXXU4BYD9:user/release-keys",
		BuildID:      "AP3A.240905.015.A2",
		Incremental:  "S928BXXU4BYD9",
		SecurityDate: "2025-05-01",
		MIDR:         "0x411fd410",
		TAC:          "35089412",
		GLVendor:     "Qualcomm",
		GLRenderer:   "Adreno (TM) 750",
	},
	{
		Template:     "s23ultra",
		Model:        "SM-S918B",
		Brand:        "samsung",
		Manufacturer: "samsung",
		Device:       "dm3q",
		Product:      "dm3qxxx",
		Board:        "kalama",
		Hardware:     "qcom",
		Fingerprint:  "samsung/dm3qxxx/dm3q:15/AP3A.240905.015.A2/S918BXXU8DYD9:user/release-keys",
		BuildID:      "AP3A.240905.015.A2",
		Incremental:  "S918BXXU8DYD9",
		SecurityDate: "2025-05-01",
		MIDR:         "0x411fd410",
		TAC:          "35015789",
		GLVendor:     "Qualcomm",
		GLRenderer:   "Adreno (TM) 740",
	},
	{
		Template:     "a54",
		Model:        "SM-A546E",
		Brand:        "samsung",
		Manufacturer: "samsung",
		Device:       "a54x",
		Product:      "a54xnsxx",
		Board:        "s5e8835",
		Hardware:     "s5e8835",
		Fingerprint:  "samsung/a54xnsxx/a54x:15/AP3A.240905.015.A2/A546EXXU9CYD1:user/release-keys",
		BuildID:      "AP3A.240905.015.A2",
		Incremental:  "A546EXXU9CYD1",
		SecurityDate: "2025-05-01",
		MIDR:         "0x411fd410",
		TAC:          "35629104",
		GLVendor:     "ARM",
		GLRenderer:   "Mali-G68",
	},
	{
		Template:     "xiaomi14pro",
		Model:        "23116PN5BC",
		Brand:        "Xiaomi",
		Manufacturer: "Xiaomi",
		Device:       "shennong",
		Product:      "shennong",
		Board:        "pineapple",
		Hardware:     "qcom",
		Fingerprint:  "Xiaomi/shennong/shennong:15/UKQ1.230804.001/OS2.0.105.0.VNBCNXM:user/release-keys",
		BuildID:      "UKQ1.230804.001",
		Incremental:  "OS2.0.105.0.VNBCNXM",
		SecurityDate: "2025-04-01",
		MIDR:         "0x411fd410",
		TAC:          "86789105",
		GLVendor:     "Qualcomm",
		GLRenderer:   "Adreno (TM) 750",
	},
	{
		Template:     "xiaomi13ultra",
		Model:        "2304FPN6DG",
		Brand:        "Xiaomi",
		Manufacturer: "Xiaomi",
		Device:       "ishtar",
		Product:      "ishtar_global",
		Board:        "kalama",
		Hardware:     "qcom",
		Fingerprint:  "Xiaomi/ishtar_global/ishtar:15/UKQ1.230804.001/OS2.0.102.0.VMAMIXM:user/release-keys",
		BuildID:      "UKQ1.230804.001",
		Incremental:  "OS2.0.102.0.VMAMIXM",
		SecurityDate: "2025-04-01",
		MIDR:         "0x411fd410",
		TAC:          "86521406",
		GLVendor:     "Qualcomm",
		GLRenderer:   "Adreno (TM) 740",
	},
	{
		Template:     "oppofindx6pro",
		Model:        "PGEM10",
		Brand:        "OPPO",
		Manufacturer: "OPPO",
		Device:       "OP5553L1",
		Product:      "PGEM10",
		Board:        "kalama",
		Hardware:     "qcom",
		Fingerprint:  "OPPO/PGEM10/OP5553L1:15/UKQ1.230924.001/T.19e84a2-1:user/release-keys",
		BuildID:      "UKQ1.230924.001",
		Incremental:  "T.19e84a2-1",
		SecurityDate: "2025-04-01",
		MIDR:         "0x411fd410",
		TAC:          "86394205",
		GLVendor:     "Qualcomm",
		GLRenderer:   "Adreno (TM) 740",
	},
}

var countryCarriers = map[string]Carrier{
	"VN": {Alpha: "Viettel", Numeric: "45204", ISO: "vn", CallingCode: "84", MobilePrefix: "98", NSNLen: 9},
	"US": {Alpha: "T-Mobile", Numeric: "310260", ISO: "us", CallingCode: "1", MobilePrefix: "415", NSNLen: 10},
	"GB": {Alpha: "Vodafone UK", Numeric: "23415", ISO: "gb", CallingCode: "44", MobilePrefix: "77", NSNLen: 10},
	"DE": {Alpha: "Telekom.de", Numeric: "26201", ISO: "de", CallingCode: "49", MobilePrefix: "151", NSNLen: 11},
	"FR": {Alpha: "Orange F", Numeric: "20801", ISO: "fr", CallingCode: "33", MobilePrefix: "6", NSNLen: 9},
	"JP": {Alpha: "NTT DOCOMO", Numeric: "44010", ISO: "jp", CallingCode: "81", MobilePrefix: "90", NSNLen: 10},
	"KR": {Alpha: "SKTelecom", Numeric: "45005", ISO: "kr", CallingCode: "82", MobilePrefix: "10", NSNLen: 10},
	"SG": {Alpha: "Singtel", Numeric: "52501", ISO: "sg", CallingCode: "65", MobilePrefix: "9", NSNLen: 8},
	"TH": {Alpha: "AIS", Numeric: "52003", ISO: "th", CallingCode: "66", MobilePrefix: "81", NSNLen: 9},
	"ID": {Alpha: "Telkomsel", Numeric: "51010", ISO: "id", CallingCode: "62", MobilePrefix: "812", NSNLen: 11},
	"AU": {Alpha: "Telstra", Numeric: "50501", ISO: "au", CallingCode: "61", MobilePrefix: "4", NSNLen: 9},
	"CA": {Alpha: "Rogers", Numeric: "302720", ISO: "ca", CallingCode: "1", MobilePrefix: "416", NSNLen: 10},
	"MY": {Alpha: "Maxis", Numeric: "50212", ISO: "my", CallingCode: "60", MobilePrefix: "12", NSNLen: 9},
	"PH": {Alpha: "Globe", Numeric: "51502", ISO: "ph", CallingCode: "63", MobilePrefix: "917", NSNLen: 10},
	"BR": {Alpha: "Vivo", Numeric: "72410", ISO: "br", CallingCode: "55", MobilePrefix: "119", NSNLen: 11},
}

// Force-stop and pm clear GMS/GSF before deleting checkin_id_token so live GMS cannot rewrite the poisoned ID.
const PlayProtectClearScript = `am force-stop com.android.vending; am force-stop com.google.android.gms; am force-stop com.google.android.gsf; pm clear com.android.vending && pm clear com.google.android.gms && pm clear com.google.android.gsf; rm -rf /data/misc_ce/0/checkin/checkin_id_token /data/misc_de/0/checkin /data/data/com.google.android.gms/files/gmscompliance; am force-stop com.android.vending; am force-stop com.google.android.gms; am force-stop com.google.android.gsf; if command -v sqlite3 >/dev/null 2>&1 && sqlite3 /data/system_ce/0/accounts_ce.db "SELECT 1 FROM accounts WHERE type=char(99,111,109,46,103,111,111,103,108,101) LIMIT 1;" 2>/dev/null | grep -q 1; then stop; sleep 2; rm -rf /data/misc_ce/0/checkin/checkin_id_token /data/misc_de/0/checkin /data/data/com.google.android.gms/files/gmscompliance; for DB in /data/system_ce/0/accounts_ce.db /data/system_de/0/accounts_de.db; do [ -f "$DB" ] && sqlite3 "$DB" "DELETE FROM accounts WHERE type=char(99,111,109,46,103,111,111,103,108,101); DELETE FROM authtokens WHERE accounts_id NOT IN (SELECT _id FROM accounts); DELETE FROM extras WHERE accounts_id NOT IN (SELECT _id FROM accounts); DELETE FROM grants WHERE accounts_id NOT IN (SELECT _id FROM accounts); DELETE FROM visibility WHERE accounts_id NOT IN (SELECT _id FROM accounts); PRAGMA wal_checkpoint(TRUNCATE);" 2>/dev/null || true; done; sync; start; fi`

var certifiedAVOProfiles = map[string]bool{
	"google-pixel-7":           true,
	"google-pixel-8-pro":       true,
	"google-pixel-9-pro":       true,
	"samsung-galaxy-s24-ultra": true,
	"samsung-galaxy-s24":       true,
	"samsung-galaxy-a54":       true,
	"samsung-galaxy-a52s-5g":   true,
	"xiaomi-mi-11":             true,
	"redmi-note-11":            true,
	"redmi-note-13-pro-5g":     true,
	"poco-f6":                  true,
	"poco-x6-pro":              true,
}

func CertifiedAVOProfile(id string) bool {
	return certifiedAVOProfiles[strings.ToLower(strings.TrimSpace(id))]
}

func IdentityTemplates() []string {
	out := make([]string, len(identityTemplates))
	for i, tpl := range identityTemplates {
		out[i] = tpl.Template
	}
	return out
}

func PickDistinctTemplate(seed string, candidates []string, used map[string]int) string {
	if len(candidates) == 0 {
		return ""
	}
	minUse := -1
	for _, c := range candidates {
		n := used[c]
		if minUse < 0 || n < minUse {
			minUse = n
		}
	}
	pool := make([]string, 0, len(candidates))
	for _, c := range candidates {
		if used[c] == minUse {
			pool = append(pool, c)
		}
	}
	h := sha256.Sum256([]byte("anyprofile-mobile-pick:" + seed))
	idx := (int(h[0])<<8 | int(h[1])) % len(pool)
	return pool[idx]
}

func IdentityFromProfile(deviceID, templateID string, props map[string]string, board, platform, hardware, glVendor, glRenderer string) (Identity, bool) {
	model := strings.TrimSpace(props["ro.product.model"])
	brand := strings.TrimSpace(props["ro.product.brand"])
	if model == "" || brand == "" {
		return Identity{}, false
	}
	mfr := strings.TrimSpace(props["ro.product.manufacturer"])
	if mfr == "" {
		mfr = brand
	}
	dev := strings.TrimSpace(props["ro.product.device"])
	if dev == "" {
		dev = strings.ToLower(strings.ReplaceAll(model, " ", "_"))
	}
	prod := strings.TrimSpace(props["ro.product.name"])
	if prod == "" {
		prod = dev
	}
	fp := strings.TrimSpace(props["ro.build.fingerprint"])
	buildID := strings.TrimSpace(props["ro.build.id"])
	inc := strings.TrimSpace(props["ro.build.version.incremental"])
	if fp != "" && (buildID == "" || inc == "") {
		if parts := strings.Split(fp, "/"); len(parts) >= 5 {
			if buildID == "" {
				buildID = parts[3]
			}
			if inc == "" {
				inc = strings.SplitN(parts[4], ":", 2)[0]
			}
		}
	}
	if buildID == "" {
		buildID = "AP3A.240905.015.A2"
	}
	if inc == "" {
		inc = "13578691"
	}
	if fp == "" {
		fp = fmt.Sprintf("%s/%s/%s:15/%s/%s:user/release-keys", brand, prod, dev, buildID, inc)
	}
	if board == "" {
		board = dev
	}
	if platform == "" {
		platform = board
	}
	if hardware == "" {
		hardware = platform
	}
	tac := tacForBrand(brand)
	h := sha256.Sum256([]byte("anyprofile-mobile-identity:" + deviceID))
	id := Identity{
		Template:     templateID,
		Model:        model,
		Brand:        brand,
		Manufacturer: mfr,
		Device:       dev,
		Product:      prod,
		Board:        board,
		Platform:     platform,
		Hardware:     hardware,
		Baseband:     "msm",
		Fingerprint:  fp,
		BuildID:      buildID,
		Incremental:  inc,
		SecurityDate: "2025-05-01",
		MIDR:         "0x411fd410",
		Serial:       strings.ToUpper(hex.EncodeToString(h[1:8])),
		IMEI:         luhnIMEI(tac, h[8:14]),
		TAC:          tac,
		GLVendor:     glVendor,
		GLRenderer:   glRenderer,
	}
	if strings.EqualFold(brand, "google") {
		id.Baseband = "g5300q-240919-241106-B-12612894"
	}
	return id, true
}

func tacForBrand(brand string) string {
	switch strings.ToLower(strings.TrimSpace(brand)) {
	case "google":
		return "35391811"
	case "samsung":
		return "35089412"
	case "xiaomi", "redmi", "poco":
		return "86789105"
	case "oneplus":
		return "86492106"
	case "oppo", "realme":
		return "86394205"
	case "vivo":
		return "86612405"
	case "asus":
		return "35762911"
	case "nothing":
		return "35841209"
	default:
		return "35482912"
	}
}

func IdentityFor(deviceID, template string) Identity {
	h := sha256.Sum256([]byte("anyprofile-mobile-identity:" + deviceID))
	var chosen Identity
	for _, tpl := range identityTemplates {
		if tpl.Template == template {
			chosen = tpl
			break
		}
	}
	if chosen.Template == "" {
		chosen = identityTemplates[int(h[0])%len(identityTemplates)]
	}
	chosen.Serial = strings.ToUpper(hex.EncodeToString(h[1:8]))
	chosen.IMEI = luhnIMEI(chosen.TAC, h[8:14])
	if chosen.Platform == "" {
		if chosen.Brand == "google" {
			chosen.Platform = "zuma"
		} else {
			chosen.Platform = chosen.Board
		}
	}
	if chosen.Baseband == "" {
		if chosen.Brand == "google" {
			chosen.Baseband = "g5300q-240919-241106-B-12612894"
		} else {
			chosen.Baseband = "msm"
		}
	}
	return chosen
}

func luhnIMEI(tac string, seed []byte) string {
	if len(tac) != 8 {
		tac = "35391811"
	}
	var digits [14]int
	for i := 0; i < 8; i++ {
		digits[i] = int(tac[i] - '0')
	}
	for i := 0; i < 6; i++ {
		digits[8+i] = int(seed[i]) % 10
	}
	sum := 0
	for i, d := range digits {
		if i%2 == 1 {
			d *= 2
			if d > 9 {
				d -= 9
			}
		}
		sum += d
	}
	check := (10 - (sum % 10)) % 10
	var b strings.Builder
	b.Grow(15)
	for _, d := range digits {
		b.WriteByte(byte('0' + d))
	}
	b.WriteByte(byte('0' + check))
	return b.String()
}

func ValidIMEI(imei string) bool {
	if len(imei) != 15 {
		return false
	}
	sum := 0
	for i := 0; i < 15; i++ {
		if imei[i] < '0' || imei[i] > '9' {
			return false
		}
		d := int(imei[i] - '0')
		if i%2 == 1 {
			d *= 2
			if d > 9 {
				d -= 9
			}
		}
		sum += d
	}
	return sum%10 == 0
}

func ParseIdentity(raw string) (Identity, bool) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return Identity{}, false
	}
	var id Identity
	if err := json.Unmarshal([]byte(raw), &id); err != nil || id.Model == "" {
		return Identity{}, false
	}
	return id, true
}

func MarshalIdentity(id Identity) string {
	b, _ := json.Marshal(id)
	return string(b)
}

func CarrierFor(country string) (Carrier, bool) {
	c, ok := countryCarriers[strings.ToUpper(strings.TrimSpace(country))]
	return c, ok
}

func CountryOrTimezone(country, tz string) string {
	if _, ok := CarrierFor(country); ok {
		return strings.ToUpper(strings.TrimSpace(country))
	}
	t := strings.ToLower(strings.TrimSpace(tz))
	switch {
	case strings.Contains(t, "ho_chi_minh"), strings.Contains(t, "saigon"):
		return "VN"
	case strings.Contains(t, "london"):
		return "GB"
	case strings.Contains(t, "berlin"):
		return "DE"
	case strings.Contains(t, "paris"):
		return "FR"
	case strings.Contains(t, "tokyo"):
		return "JP"
	case strings.Contains(t, "seoul"):
		return "KR"
	case strings.Contains(t, "singapore"):
		return "SG"
	case strings.Contains(t, "bangkok"):
		return "TH"
	case strings.Contains(t, "jakarta"), strings.Contains(t, "makassar"), strings.Contains(t, "jayapura"):
		return "ID"
	case strings.HasPrefix(t, "australia/"):
		return "AU"
	case strings.Contains(t, "toronto"), strings.Contains(t, "vancouver"), strings.Contains(t, "montreal"), strings.Contains(t, "edmonton"):
		return "CA"
	case strings.Contains(t, "kuala_lumpur"):
		return "MY"
	case strings.Contains(t, "manila"):
		return "PH"
	case strings.Contains(t, "sao_paulo"):
		return "BR"
	default:
		return "US"
	}
}

func SIMFor(deviceID, country, imei string) SIMProfile {
	c, ok := CarrierFor(country)
	if !ok {
		c = countryCarriers["US"]
	}
	if !ValidIMEI(imei) {
		imei = IdentityFor(deviceID, "").IMEI
	}
	h := sha256.Sum256([]byte("anyprofile-mobile-sim:" + deviceID + ":" + c.Numeric))
	digits := func(start, n int) string {
		var b strings.Builder
		b.Grow(n)
		for i := 0; i < n; i++ {
			b.WriteByte(byte('0' + int(h[(start+i)%len(h)])%10))
		}
		return b.String()
	}
	imsi := c.Numeric + digits(0, 15-len(c.Numeric))
	iccidBody := "89" + c.CallingCode + c.Numeric[3:]
	iccidBody += digits(10, 19-len(iccidBody))
	iccid := iccidBody + string(byte('0'+luhnCheckDigit(iccidBody)))
	msisdn := "+" + c.CallingCode + c.MobilePrefix + digits(20, c.NSNLen-len(c.MobilePrefix))
	return SIMProfile{
		PLMN:     c.Numeric,
		Operator: c.Alpha,
		IMSI:     imsi,
		ICCID:    iccid,
		MSISDN:   msisdn,
		IMEI:     imei,
	}
}

func luhnCheckDigit(payload string) int {
	sum := 0
	n := len(payload)
	for i := 0; i < n; i++ {
		d := int(payload[i] - '0')
		if (n-i)%2 == 1 {
			d *= 2
			if d > 9 {
				d -= 9
			}
		}
		sum += d
	}
	return (10 - (sum % 10)) % 10
}

func validPropValue(v string) bool {
	if v == "" || len(v) > 200 {
		return false
	}
	for _, r := range v {
		if r < 0x20 || r > 0x7e || r == '\'' || r == '"' || r == '\\' || r == '$' || r == '`' || r == ';' || r == '|' || r == '&' {
			return false
		}
	}
	return true
}

func RenderIdentityScript(id Identity) (string, error) {
	props := [][2]string{
		{"ro.product.model", id.Model},
		{"ro.product.brand", id.Brand},
		{"ro.product.manufacturer", id.Manufacturer},
		{"ro.product.device", id.Device},
		{"ro.product.name", id.Product},
		{"ro.product.board", id.Board},
		{"ro.product.system.model", id.Model},
		{"ro.product.system.brand", id.Brand},
		{"ro.product.system.manufacturer", id.Manufacturer},
		{"ro.product.system.device", id.Device},
		{"ro.product.system.name", id.Product},
		{"ro.product.vendor.model", id.Model},
		{"ro.product.vendor.brand", id.Brand},
		{"ro.product.vendor.manufacturer", id.Manufacturer},
		{"ro.product.vendor.device", id.Device},
		{"ro.product.vendor.name", id.Product},
		{"ro.build.fingerprint", id.Fingerprint},
		{"ro.system.build.fingerprint", id.Fingerprint},
		{"ro.vendor.build.fingerprint", id.Fingerprint},
		{"ro.bootimage.build.fingerprint", id.Fingerprint},
		{"ro.build.id", id.BuildID},
		{"ro.build.version.incremental", id.Incremental},
		{"ro.build.version.security_patch", id.SecurityDate},
		{"ro.build.tags", "release-keys"},
		{"ro.build.type", "user"},
		{"ro.debuggable", "0"},
		{"ro.secure", "1"},
		{"ro.boot.verifiedbootstate", "green"},
		{"ro.boot.flash.locked", "1"},
		{"ro.boot.vbmeta.device_state", "locked"},
		{"ro.serialno", id.Serial},
		{"ro.boot.serialno", id.Serial},
		{"ro.hardware", id.Hardware},
		{"ro.boot.hardware", id.Hardware},
		{"ro.board.platform", id.Platform},
		{"ro.boot.baseband", id.Baseband},
		{"ro.build.product", id.Product},
		{"ro.boot.mode", "normal"},
		{"ro.kernel.qemu", "0"},
		{"ro.boot.qemu", "0"},
	}
	var b strings.Builder
	b.WriteString("#!/system/bin/sh\n")
	b.WriteString("# AnyProfile per-device identity (applied in post-fs-data)\n")
	b.WriteString("RESETPROP=$(command -v resetprop || echo /data/adb/magisk/magisk)\n")
	b.WriteString("rp() {\n")
	b.WriteString("  if [ \"$RESETPROP\" = \"/data/adb/magisk/magisk\" ]; then\n")
	b.WriteString("    /data/adb/magisk/magisk resetprop \"$@\"\n")
	b.WriteString("  else\n")
	b.WriteString("    \"$RESETPROP\" \"$@\"\n")
	b.WriteString("  fi\n")
	b.WriteString("}\n")
	for _, kv := range props {
		if !validPropValue(kv[1]) {
			return "", fmt.Errorf("invalid identity property %s=%q", kv[0], kv[1])
		}
		fmt.Fprintf(&b, "rp '%s' '%s'\n", kv[0], kv[1])
	}
	b.WriteString("for p in $(getprop | sed -n 's/^\\[\\(ro\\.lineage\\.[^]]*\\)\\].*/\\1/p'); do\n")
	b.WriteString("  rp --delete \"$p\"\n")
	b.WriteString("done\n")
	return b.String(), nil
}

func CarrierShellScript(country string) string {
	c, ok := CarrierFor(country)
	if !ok {
		return ""
	}
	if !validPropValue(c.Alpha) || !validPropValue(c.Numeric) || !validPropValue(c.ISO) {
		return ""
	}
	return fmt.Sprintf(
		"su -c \"resetprop gsm.operator.alpha '%s'; resetprop gsm.sim.operator.alpha '%s'; resetprop gsm.operator.numeric '%s'; resetprop gsm.sim.operator.numeric '%s'; resetprop gsm.operator.iso-country '%s'; resetprop gsm.sim.operator.iso-country '%s'; resetprop gsm.sim.state READY\"",
		c.Alpha, c.Alpha, c.Numeric, c.Numeric, c.ISO, c.ISO,
	)
}

func BatteryShellScript(deviceID string) string {
	h := sha256.Sum256([]byte("anyprofile-mobile-battery:" + deviceID))
	level := 58 + int(h[0])%32
	return fmt.Sprintf("dumpsys battery unplug; dumpsys battery set level %d; dumpsys battery set status 3", level)
}
