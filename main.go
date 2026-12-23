// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import (
	"embed"
	"log"
	"os"
	goruntime "runtime"

	"github.com/wailsapp/wails/v2"
	"github.com/wailsapp/wails/v2/pkg/options"
	"github.com/wailsapp/wails/v2/pkg/options/assetserver"
	"github.com/wailsapp/wails/v2/pkg/options/mac"
)

//go:embed all:frontend/dist
var assets embed.FS

func main() {
	ownerOnlyFiles()
	smokeMode, smokeScreenshot := parseSmokeArgs(os.Args[1:])
	app := NewApp()
	app.smokeMode = smokeMode
	app.smokeScreenshot = smokeScreenshot
	var singleLock *options.SingleInstanceLock
	if !smokeMode {
		singleLock = &options.SingleInstanceLock{
			UniqueId: "dev.anyprofile.app",
			OnSecondInstanceLaunch: func(data options.SecondInstanceData) {
				if pkg := launchAPKArg(data.Args); pkg != "" {
					go func() { _ = app.LaunchAPK(pkg, "") }()
					return
				}
				app.showMainWindow()
			},
		}
	}
	err := wails.Run(&options.App{
		Title:     "AnyProfile",
		Width:     1200,
		Height:    760,
		MinWidth:  960,
		MinHeight: 600,
		AssetServer: &assetserver.Options{
			Assets: assets,
		},
		Menu:               appMenu(app, "en"),
		HideWindowOnClose:  !smokeMode && goruntime.GOOS == "darwin",
		OnStartup:          app.startup,
		OnBeforeClose:      app.beforeClose,
		OnShutdown:         app.shutdown,
		SingleInstanceLock: singleLock,
		Mac: &mac.Options{
			TitleBar: mac.TitleBarHiddenInset(),
			About:    &mac.AboutInfo{Title: "AnyProfile", Message: "Multi-profile browser manager for creators.\nAGPL-3.0-or-later."},
		},
		Bind: []interface{}{app},
	})
	if err != nil {
		log.Fatal(err)
	}
	if smokeMode {
		os.Exit(app.smokeExitCode())
	}
}

func parseSmokeArgs(args []string) (bool, string) {
	var smoke bool
	var shot string
	for i := 0; i < len(args); i++ {
		switch args[i] {
		case "--smoke-test":
			smoke = true
		case "--screenshot":
			if i+1 < len(args) {
				shot = args[i+1]
				i++
			}
		}
	}
	return smoke, shot
}

func launchAPKArg(args []string) string {
	for i := 0; i+1 < len(args); i++ {
		if args[i] == "--launch-apk" && args[i+1] != "" {
			return args[i+1]
		}
	}
	return ""
}
