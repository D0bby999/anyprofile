// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/agent"
	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/mobile/realtime"
	"github.com/D0bby999/anyprofile/internal/store"
)

type Profile struct {
	ID                   string   `json:"id"`
	Serial               int      `json:"serial"`
	Name                 string   `json:"name"`
	Sites                []string `json:"sites"`
	Tags                 []string `json:"tags"`
	State                string   `json:"state"`
	Mode                 string   `json:"mode,omitempty"`
	DevToolsPort         int      `json:"devtoolsPort"`
	WebSocketDebuggerURL string   `json:"webSocketDebuggerUrl,omitempty"`
}

type Backend interface {
	Profiles() ([]Profile, error)
	Start(ctx context.Context, id string, devtools bool) error
	StartHeadless(ctx context.Context, id string, devtools bool) error
	Stop(id string) error
	Pipe(id string) (agent.Conn, bool)
}

type Server struct {
	backend          Backend
	log              *slog.Logger
	port             int
	token            [32]byte
	srv              *http.Server
	devtoolsURL      func(port int) string
	Agent            *agent.Hub
	Uploads, Recipes string
	ProRecipes       string
	Mobile           MobileBackend
	APK              APKBackend
	Media            MediaBackend
	Realtime         *realtime.Hub
	prompts          promptSet
	App              AppBackend
	AgentManage      bool
	Traces           string
	Flows            string
	traceMu          sync.Mutex
	leases           leaseStore
	handoffs         handoffStore
	openMu           sync.Mutex
	profileOpenLocks map[string]*sync.Mutex
	originsMu        sync.RWMutex
	srvOrigins       map[any][]string
	OnHandoff        func()
}

func New(b Backend, log *slog.Logger, port int, token string) *Server {
	return &Server{backend: b, log: log, port: port, token: sha256.Sum256([]byte(token)), devtoolsURL: browserWSURL}
}

func (s *Server) Start() error {
	ln, err := net.Listen("tcp", "127.0.0.1:"+strconv.Itoa(s.port))
	if err != nil {
		return apperr.Newf("api_port_busy", "port %d is in use", s.port)
	}
	s.srv = &http.Server{Handler: s.Handler(), ReadHeaderTimeout: 5 * time.Second}
	go s.srv.Serve(ln)
	s.log.Info("api listening", "addr", ln.Addr().String())
	return nil
}

func (s *Server) Close() {
	if s.Realtime != nil {
		s.Realtime.Close()
	}
	if s.srv == nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	s.srv.Shutdown(ctx)
	s.log.Info("api stopped")
}

func (s *Server) Handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /v1/profiles", s.list)
	mux.HandleFunc("GET /v1/profiles/{id}", s.get)
	mux.HandleFunc("POST /v1/profiles/{id}/start", s.start)
	mux.HandleFunc("POST /v1/profiles/{id}/stop", s.stop)
	mux.HandleFunc("POST /v1/act", s.act)
	mux.HandleFunc("POST /v1/run", s.run)
	mux.HandleFunc("GET /v1/find", s.findAct)
	mux.HandleFunc("GET /v1/trace", s.traceTail)
	mux.HandleFunc("POST /v1/sessions", s.createSession)
	mux.HandleFunc("POST /v1/sessions/{id}/heartbeat", s.sessionHeartbeat)
	mux.HandleFunc("DELETE /v1/sessions/{id}", s.releaseSession)
	mux.HandleFunc("GET /v1/sessions/{id}/record", s.sessionRecord)
	mux.HandleFunc("GET /v1/flows", s.listFlows)
	mux.HandleFunc("POST /v1/flows", s.saveFlow)
	mux.HandleFunc("DELETE /v1/flows/{name}", s.deleteFlow)
	mux.HandleFunc("POST /v1/flows/{name}/run", s.runFlowHTTP)
	mux.HandleFunc("GET /v1/mobile/{id}/stream", s.mobileStreamWS)
	if s.Agent != nil {
		mux.Handle("/mcp", s.mcpHandler())
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		rec := &statusWriter{ResponseWriter: w, code: http.StatusOK}
		if code, msg := s.refuse(r); code != 0 {
			writeErr(rec, code, apperr.New(msg, "request refused"))
		} else {
			mux.ServeHTTP(rec, r)
		}
		s.log.Info("api", "method", r.Method, "path", r.URL.Path, "status", rec.code)
	})
}

func (s *Server) refuse(r *http.Request) (int, string) {
	if r.Header.Get("Origin") != "" {
		return http.StatusForbidden, "api_origin"
	}
	port := ":" + strconv.Itoa(s.port)
	if r.Host != "127.0.0.1"+port && r.Host != "localhost"+port {
		return http.StatusForbidden, "api_host"
	}
	tok, ok := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
	sum := sha256.Sum256([]byte(tok))
	if !ok || subtle.ConstantTimeCompare(sum[:], s.token[:]) != 1 {
		return http.StatusUnauthorized, "api_token"
	}
	return 0, ""
}

func (s *Server) list(w http.ResponseWriter, _ *http.Request) {
	ps, err := s.backend.Profiles()
	if err != nil {
		writeErr(w, http.StatusInternalServerError, err)
		return
	}
	if ps == nil {
		ps = []Profile{}
	}
	writeJSON(w, http.StatusOK, map[string]any{"profiles": ps})
}

func (s *Server) find(id string) (Profile, error) {
	ps, err := s.backend.Profiles()
	if err != nil {
		return Profile{}, err
	}
	for _, p := range ps {
		if p.ID == id {
			if p.DevToolsPort > 0 {
				p.WebSocketDebuggerURL = s.devtoolsURL(p.DevToolsPort)
			}
			return p, nil
		}
	}
	return Profile{}, store.ErrNotFound
}

func (s *Server) get(w http.ResponseWriter, r *http.Request) {
	p, err := s.find(r.PathValue("id"))
	if err != nil {
		writeErr(w, statusOf(err), err)
		return
	}
	writeJSON(w, http.StatusOK, p)
}

func wantAgentMode(mode string, headless *bool) bool {
	m := strings.TrimSpace(mode)
	if strings.EqualFold(m, "normal") {
		return false
	}
	if strings.EqualFold(m, "agent") {
		return true
	}
	if headless != nil {
		return *headless
	}
	return true
}

func (s *Server) start(w http.ResponseWriter, r *http.Request) {
	var in struct {
		DevTools bool   `json:"devtools"`
		Headless *bool  `json:"headless"`
		Mode     string `json:"mode"`
	}
	body, err := io.ReadAll(io.LimitReader(r.Body, 4096))
	if err == nil && len(strings.TrimSpace(string(body))) > 0 {
		err = json.Unmarshal(body, &in)
	}
	if err != nil {
		writeErr(w, http.StatusBadRequest, apperr.New("api_bad_body", "the body must be JSON like {\"devtools\": true}"))
		return
	}
	id := r.PathValue("id")
	if _, err := s.find(id); err != nil {
		writeErr(w, statusOf(err), err)
		return
	}
	start := s.backend.Start
	if wantAgentMode(in.Mode, in.Headless) {
		start = s.backend.StartHeadless
	}
	if err := start(r.Context(), id, in.DevTools); err != nil {
		writeErr(w, statusOf(err), err)
		return
	}
	s.get(w, r)
}

func (s *Server) stop(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	if _, err := s.find(id); err != nil {
		writeErr(w, statusOf(err), err)
		return
	}
	if err := s.backend.Stop(id); err != nil {
		writeErr(w, statusOf(err), err)
		return
	}
	(&s.leases).releaseKey("profile:" + id)
	s.get(w, r)
}

func browserWSURL(port int) string {
	c := http.Client{Timeout: 3 * time.Second}
	resp, err := c.Get(fmt.Sprintf("http://127.0.0.1:%d/json/version", port))
	if err != nil {
		return ""
	}
	defer resp.Body.Close()
	var v struct {
		URL string `json:"webSocketDebuggerUrl"`
	}
	json.NewDecoder(resp.Body).Decode(&v)
	return v.URL
}

func statusOf(err error) int {
	var ae *apperr.Error
	switch {
	case errors.Is(err, store.ErrNotFound):
		return http.StatusNotFound
	case errors.As(err, &ae):
		return http.StatusConflict
	default:
		return http.StatusInternalServerError
	}
}

func writeErr(w http.ResponseWriter, status int, err error) {
	code, msg := "internal", err.Error()
	var ae *apperr.Error
	if errors.As(err, &ae) {
		code, msg = ae.Code, ae.Msg
	} else if errors.Is(err, store.ErrNotFound) {
		code, msg = "not_found", "no such profile"
	}
	body := map[string]any{"code": code, "message": msg}
	if ae != nil && ae.Retry != "" {
		body["disposition"] = map[string]string{"retry": ae.Retry}
	}
	writeJSON(w, status, map[string]any{"error": body})
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(v)
}

type statusWriter struct {
	http.ResponseWriter
	code int
}

func (w *statusWriter) WriteHeader(code int) {
	w.code = code
	w.ResponseWriter.WriteHeader(code)
}

func (w *statusWriter) Unwrap() http.ResponseWriter { return w.ResponseWriter }

func (w *statusWriter) Flush() {
	if f, ok := w.ResponseWriter.(http.Flusher); ok {
		f.Flush()
	}
}
