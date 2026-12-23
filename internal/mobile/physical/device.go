// SPDX-License-Identifier: AGPL-3.0-or-later

package physical

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os/exec"
	"strings"
)

const (
	TransportUSB  = "usb"
	TransportWiFi = "wifi"

	ControlRemote         = "remote_mirror"
	ControlDirectOnDevice = "direct_on_device"
)

var (
	ErrDeviceNotApproved  = errors.New("physical device is not approved by host owner")
	ErrDeviceUnauthorized = errors.New("physical device USB debugging authorization revoked or pending")
	ErrDeviceDisconnected = errors.New("physical device is disconnected or offline")
	ErrDeviceNotFound     = errors.New("approved physical device not found")
	ErrInvalidEndpoint    = errors.New("invalid Wi-Fi debugging host:port")
)

// AttachedDevice describes one entry from `adb devices -l`.
type AttachedDevice struct {
	Serial    string `json:"serial"`
	State     string `json:"state"`
	Transport string `json:"transport"`
	Model     string `json:"model,omitempty"`
	Product   string `json:"product,omitempty"`
}

// ParseDevices parses `adb devices -l` output into structured USB/Wi-Fi entries.
func ParseDevices(out string) []AttachedDevice {
	var list []AttachedDevice
	for _, raw := range strings.Split(out, "\n") {
		line := strings.TrimSpace(raw)
		if line == "" || strings.HasPrefix(line, "List of devices") || strings.HasPrefix(line, "*") {
			continue
		}
		fields := strings.Fields(line)
		if len(fields) < 2 {
			continue
		}
		d := AttachedDevice{
			Serial:    fields[0],
			State:     fields[1],
			Transport: TransportUSB,
		}
		if isWiFiSerial(d.Serial) {
			d.Transport = TransportWiFi
		}
		for _, f := range fields[2:] {
			k, v, ok := strings.Cut(f, ":")
			if !ok {
				continue
			}
			switch k {
			case "model":
				d.Model = v
			case "product":
				d.Product = v
			}
		}
		list = append(list, d)
	}
	return list
}

func isWiFiSerial(serial string) bool {
	if strings.Contains(serial, "_adb-tls-connect._tcp") {
		return true
	}
	host, port, err := net.SplitHostPort(serial)
	return err == nil && host != "" && port != ""
}

// Registry tracks explicitly owner-approved physical devices.
// Unknown devices are never auto-selected or auto-connected.
type Registry struct {
	approved map[string]bool
}

func NewRegistry(approvedSerials ...string) *Registry {
	r := &Registry{approved: make(map[string]bool, len(approvedSerials))}
	for _, s := range approvedSerials {
		r.Approve(s)
	}
	return r
}

func (r *Registry) Approve(serial string) {
	if s := strings.TrimSpace(serial); s != "" {
		r.approved[s] = true
	}
}

func (r *Registry) Revoke(serial string) {
	delete(r.approved, strings.TrimSpace(serial))
}

func (r *Registry) IsApproved(serial string) bool {
	return r.approved[strings.TrimSpace(serial)]
}

// Select picks an approved device from `attached`, preferring USB over Wi-Fi.
// If targetSerial is non-empty, only that exact serial may be selected.
func (r *Registry) Select(attached []AttachedDevice, targetSerial string) (AttachedDevice, error) {
	targetSerial = strings.TrimSpace(targetSerial)
	if targetSerial != "" {
		if !r.IsApproved(targetSerial) {
			return AttachedDevice{}, ErrDeviceNotApproved
		}
		for _, d := range attached {
			if d.Serial != targetSerial {
				continue
			}
			return validateReady(d)
		}
		return AttachedDevice{}, ErrDeviceDisconnected
	}

	var wifiFallback *AttachedDevice
	var lastErr error
	for _, d := range attached {
		if !r.IsApproved(d.Serial) {
			continue
		}
		ready, err := validateReady(d)
		if err != nil {
			lastErr = err
			continue
		}
		if ready.Transport == TransportUSB {
			return ready, nil
		}
		if wifiFallback == nil {
			cp := ready
			wifiFallback = &cp
		}
	}
	if wifiFallback != nil {
		return *wifiFallback, nil
	}
	if lastErr != nil {
		return AttachedDevice{}, lastErr
	}
	return AttachedDevice{}, ErrDeviceNotFound
}

func validateReady(d AttachedDevice) (AttachedDevice, error) {
	switch d.State {
	case "device":
		return d, nil
	case "unauthorized":
		return AttachedDevice{}, ErrDeviceUnauthorized
	case "offline":
		return AttachedDevice{}, ErrDeviceDisconnected
	default:
		return AttachedDevice{}, fmt.Errorf("%w (%s)", ErrDeviceDisconnected, d.State)
	}
}

// PairWiFi runs explicit `adb pair` then `adb connect` only for an already-approved endpoint.
func (r *Registry) PairWiFi(ctx context.Context, adbBin, pairAddr, pairCode, connectAddr string) error {
	if _, _, err := net.SplitHostPort(pairAddr); err != nil {
		return ErrInvalidEndpoint
	}
	if _, _, err := net.SplitHostPort(connectAddr); err != nil {
		return ErrInvalidEndpoint
	}
	if strings.TrimSpace(pairCode) == "" {
		return errors.New("pairing code is required")
	}
	if !r.IsApproved(connectAddr) {
		return ErrDeviceNotApproved
	}
	if out, err := exec.CommandContext(ctx, adbBin, "pair", pairAddr, pairCode).CombinedOutput(); err != nil {
		return fmt.Errorf("adb pair: %w: %s", err, strings.TrimSpace(string(out)))
	}
	if out, err := exec.CommandContext(ctx, adbBin, "connect", connectAddr).CombinedOutput(); err != nil {
		return fmt.Errorf("adb connect: %w: %s", err, strings.TrimSpace(string(out)))
	}
	return nil
}

// WindowHasSecureFlag detects FLAG_SECURE or screen-capture restriction in `dumpsys window windows`.
func WindowHasSecureFlag(dumpsysWindow string) bool {
	return strings.Contains(dumpsysWindow, "FLAG_SECURE") ||
		strings.Contains(dumpsysWindow, "isSecure=true") ||
		strings.Contains(dumpsysWindow, "SECURE_CAPTURE")
}

// Session manages streaming/control state for one approved physical phone.
// When an app restricts screen sharing, streaming and remote input stop immediately.
type Session struct {
	Serial         string
	Transport      string
	Streaming      bool
	RemoteControl  bool
	ControlMode    string
	OnStopCallback func()
}

func NewSession(d AttachedDevice) *Session {
	return &Session{
		Serial:        d.Serial,
		Transport:     d.Transport,
		Streaming:     true,
		RemoteControl: true,
		ControlMode:   ControlRemote,
	}
}

// ApplyScreenPolicy halts screen mirroring and remote input when restricted=true
// so the user interacts directly on the physical phone.
func (s *Session) ApplyScreenPolicy(restricted bool) {
	if restricted {
		wasActive := s.Streaming || s.RemoteControl
		s.Streaming = false
		s.RemoteControl = false
		s.ControlMode = ControlDirectOnDevice
		if wasActive && s.OnStopCallback != nil {
			s.OnStopCallback()
		}
		return
	}
	s.Streaming = true
	s.RemoteControl = true
	s.ControlMode = ControlRemote
}
