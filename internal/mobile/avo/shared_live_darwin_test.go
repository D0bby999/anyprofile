// SPDX-License-Identifier: AGPL-3.0-or-later

package avo

import (
	"context"
	"crypto/sha256"
	"fmt"
	"io/fs"
	"net"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
	"github.com/D0bby999/anyprofile/internal/mobile/vm"
)

const sharedLabPort = 15237

var liteLabDigest string

var maxUsersLine = regexp.MustCompile(`^Maximum supported (switchable )?users: [0-9]+$`)

func TestSharedLabMaxUsers(t *testing.T) {
	for line, want := range map[string]bool{
		"Maximum supported switchable users: 4":    true,
		"Maximum supported users: 1":               true,
		"Maximum supported running users: 3":       false,
		"Maximum supported users of type guest: 2": false,
		"Maximum supported users: error":           false,
	} {
		if maxUsersLine.MatchString(line) != want {
			t.Errorf("unexpected match for %q", line)
		}
	}
}

func sharedLabPreflight(u *user.User, port int, free int64, env []string) error {
	if u.Username != "anymobileqa" || u.Uid != strconv.Itoa(os.Geteuid()) || os.Geteuid() == 0 || os.Getuid() != os.Geteuid() {
		return fmt.Errorf("dedicated QA login required")
	}
	if port != sharedLabPort {
		return fmt.Errorf("build the lab with its own ADB port")
	}
	home := ""
	for _, entry := range env {
		key, value, _ := strings.Cut(entry, "=")
		if key == "HOME" {
			home = value
		}
		if strings.HasPrefix(key, "ANDROID_") || strings.HasPrefix(key, "ADB_") || strings.HasPrefix(key, "ANYPROFILE_") {
			return fmt.Errorf("inherited %s is not allowed", key)
		}
	}
	if home != u.HomeDir || !filepath.IsAbs(home) {
		return fmt.Errorf("wrong QA home")
	}
	if free < 16<<30 {
		return fmt.Errorf("need 6 GiB for the offline probe plus 10 GiB reserve; available %.2f GiB", float64(free)/(1<<30))
	}
	return nil
}

func checkLabTree(root, want string) error {
	if real, err := filepath.EvalSymlinks(root); err != nil || real != root || !filepath.IsAbs(root) {
		return fmt.Errorf("invalid lab root")
	}
	h := sha256.New()
	err := fs.WalkDir(os.DirFS(root), ".", func(path string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		if !d.Type().IsRegular() {
			return fmt.Errorf("unexpected lab entry: %s", path)
		}
		sum, err := engine.SHA256File(filepath.Join(root, path))
		if err != nil {
			return err
		}
		fmt.Fprintf(h, "%s  %s\n", sum, path)
		return nil
	})
	if err != nil {
		return err
	}
	if fmt.Sprintf("%x", h.Sum(nil)) != want {
		return fmt.Errorf("lab runtime or image digest mismatch")
	}
	return nil
}

func TestSharedLabPreflight(t *testing.T) {
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	u := &user.User{Username: "anymobileqa", HomeDir: root, Uid: strconv.Itoa(os.Geteuid())}
	env := []string{"HOME=" + root}
	if err := sharedLabPreflight(u, sharedLabPort, 16<<30, env); os.Geteuid() != 0 && err != nil {
		t.Fatal(err)
	}
	for _, bad := range []string{"HOME=/other", "ANDROID_SERIAL=personal", "ADB_SERVER_SOCKET=tcp:localhost:5137", "ANYPROFILE_DATA_DIR=/other"} {
		if sharedLabPreflight(u, sharedLabPort, 16<<30, append(env, bad)) == nil {
			t.Fatalf("accepted %s", bad)
		}
	}
	if sharedLabPreflight(u, 5137, 16<<30, env) == nil || sharedLabPreflight(u, sharedLabPort, (16<<30)-1, env) == nil {
		t.Fatal("accepted the personal port or insufficient space")
	}
	u.Uid = "-1"
	if sharedLabPreflight(u, sharedLabPort, 16<<30, env) == nil {
		t.Fatal("accepted wrong UID")
	}
	empty := fmt.Sprintf("%x", sha256.Sum256(nil))
	if err := checkLabTree(root, empty); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "extra"), nil, 0600); err != nil {
		t.Fatal(err)
	}
	if checkLabTree(root, empty) == nil {
		t.Fatal("accepted unverified content")
	}
	if err := os.Remove(filepath.Join(root, "extra")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(root, filepath.Join(root, "redirect")); err != nil {
		t.Fatal(err)
	}
	if checkLabTree(root, empty) == nil || checkLabTree(filepath.Join(root, "redirect"), empty) == nil {
		t.Fatal("accepted symlink")
	}
}

func TestSharedLabCapabilities(t *testing.T) {
	if os.Getenv("ANYAPK_LAB") != "offline-probe" {
		t.Skip("requires an isolated QA login and opt-in build")
	}
	u, err := user.Current()
	if err != nil {
		t.Fatal(err)
	}
	free, err := mobile.FreeBytes(u.HomeDir)
	if err != nil {
		t.Fatal(err)
	}
	if err := sharedLabPreflight(u, adb.ServerPort, free, os.Environ()); err != nil {
		t.Fatal(err)
	}
	ln, err := net.Listen("tcp4", fmt.Sprintf("127.0.0.1:%d", sharedLabPort))
	if err != nil {
		t.Fatal("QA ADB listener already in use")
	}
	defer ln.Close()
	src := filepath.Join(u.HomeDir, "AnyMobileQA/data/mobile/avo")
	digest := "e825f8f26d2159c9c6a1e823b56cabea7e58bcda84154fac447bdd32ca608864"
	if liteLabDigest != "" {
		if !isHexSHA256(liteLabDigest) {
			t.Fatal("invalid lab digest")
		}
		src = filepath.Join(u.HomeDir, "AnyMobileQA/lite/avo")
		digest = liteLabDigest
	}
	if err := checkLabTree(src, digest); err != nil {
		t.Fatal(err)
	}
	base, err := os.MkdirTemp(u.HomeDir, ".anyapk-")
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if err := os.RemoveAll(base); err != nil {
			t.Error(err)
		}
	}()
	t.Setenv("HOME", base)
	t.Setenv("TMPDIR", base)
	t.Setenv("ANYPROFILE_DATA_DIR", base)
	root := filepath.Join(base, "avo")
	if err := exec.Command("/bin/cp", "-cR", src, root).Run(); err != nil {
		t.Fatal(err)
	}
	if err := checkLabTree(root, digest); err != nil {
		t.Fatal(err)
	}
	rt, err := Locate(root)
	if err != nil {
		t.Fatal(err)
	}
	inst := filepath.Join(base, "instance")
	if err := os.Mkdir(inst, 0700); err != nil {
		t.Fatal(err)
	}
	if err := prepareBlankUserdata(inst); err != nil {
		t.Fatal(err)
	}
	// Reserve the fallback TCP port until shutdown; clients must use our private socket.
	socket := "localfilesystem:" + filepath.Join(base, "adb.sock")
	t.Setenv("ADB_SERVER_SOCKET", socket)
	server := exec.Command(rt.ADB, "-L", socket, "--one-device", "anyapk-offline-no-usb", "server", "nodaemon")
	if err := server.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() {
		_ = server.Process.Kill()
		_ = server.Wait()
	}()
	ready, stop := context.WithTimeout(t.Context(), 8*time.Second)
	defer stop()
	if err := waitSocket(ready, filepath.Join(base, "adb.sock"), nil); err != nil {
		t.Fatal("private ADB socket not ready")
	}
	client := adb.Client{Bin: rt.ADB}
	check := exec.CommandContext(ready, rt.ADB, "devices")
	check.Env = client.Env()
	if out, err := check.Output(); err != nil || strings.TrimSpace(string(out)) != "List of devices attached" {
		t.Fatal("private ADB server is not empty or not reachable")
	}
	d := New(filepath.Join(base, "runtime"), base, nil)
	d.labEnforcing = liteLabDigest != ""
	dev := mobile.Device{ID: filepath.Base(base), CPUs: 2, RAMMB: 2048, ScreenW: 540, ScreenH: 1170, Density: 220}
	p, err := d.launchVMM(t.Context(), rt, dev, inst, vm.OfflineDialer(), 4*time.Minute, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("lab boot: pid=%d freeMiB=%d", p.pid, free>>20)
	defer func() {
		ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		defer cancel()
		p.skipAutoTrim = true
		if err := d.shutdownProc(ctx, p); err != nil {
			t.Error(err)
		}
	}()
	ctx, cancel := context.WithTimeout(t.Context(), 30*time.Second)
	defer cancel()
	for _, probe := range []struct{ command, pattern string }{
		{"getprop ro.build.version.sdk", `^37$`},
		{"getprop ro.build.version.security_patch", `^\d{4}-\d{2}-\d{2}$`},
		{"getprop ro.product.cpu.abilist", `^[a-z0-9_,-]+$`},
		{"getconf PAGE_SIZE", `^(4096|16384|65536)$`},
		{"getenforce", `^Enforcing$`},
		{"getprop ro.crypto.state", `^encrypted$`},
		{"cmd overlay lookup android android:bool/config_localDisplaysMirrorContent", `^(true|false)$`},
		{"cmd overlay lookup android android:bool/config_perDisplayFocusEnabled", `^(true|false)$`},
		{"pm get-max-users", maxUsersLine.String()},
		{"pm get-max-running-users", `^Maximum supported running users: [0-9]+$`},
		{"cmd user is-visible-background-users-supported", `^(true|false)$`},
		{"pm has-feature android.software.activities_on_secondary_displays", `^(true|false)$`},
		{"cmd overlay lookup android android:integer/config_multiuserMaxRunningUsers", `^[0-9]+$`},
		{"cmd overlay lookup android android:bool/config_multiuserVisibleBackgroundUsers", `^(true|false)$`},
		{"cmd overlay lookup android android:bool/config_multiuserVisibleBackgroundUsersOnDefaultDisplay", `^(true|false)$`},
	} {
		value, err := p.adb.Shell(ctx, probe.command)
		if d.labEnforcing && probe.command == "getenforce" && (err != nil || strings.TrimSpace(value) != "Enforcing") {
			t.Fatal("lab SELinux enforcement not confirmed")
		}
		if probe.command == "getenforce" && err == nil && (value == "Permissive" || value == "Disabled") {
			t.Errorf("lab SELinux: %s, expected Enforcing", value)
			continue
		}
		if err != nil || !regexp.MustCompile(probe.pattern).MatchString(strings.TrimSpace(value)) {
			t.Errorf("missing or unexpected result for %s", probe.command)
			continue
		}
		t.Logf("%s: %s", probe.command, value)
	}
	installSharedFixtures(t, p.adb, inst)
	t.Run("Primary", func(t *testing.T) { probeLabPrimary(t, p) })
	t.Run("Displays", func(t *testing.T) { probeSharedDisplays(t, p.adb) })
	t.Run("Scanouts", func(t *testing.T) { probeSharedScanouts(t, p, false) })
	t.Run("Extended", func(t *testing.T) { probeSharedScanouts(t, p, true) })
}
