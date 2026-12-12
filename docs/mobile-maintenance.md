# Bảo trì máy mobile: nguồn, phiên bản, cách cập nhật

Tài liệu cho người bảo trì AnyProfile. Mỗi thành phần bên ngoài của máy mobile: lấy từ đâu, giấy phép, đang ghim
bản nào, ghim ở dòng code nào, cập nhật ra sao và kiểm bằng gì. Dữ liệu kiểm ngày **2026-10-24**.

Tài liệu liên quan:

- `docs/mobile.md`: máy mobile chạy thế nào (cho người dùng).
- `docs/mobile-apps.md`: cài app trong máy (cho người dùng).
- `docs/anymobile-runtime.md`: dựng, ký và phát hành runtime macOS.
- `docs/releasing.md`, mục "AnyMobile runtime": các bước phát hành.
- `docs/manual-testing.md`, "Phần C: máy mobile": checklist test tay.
- `docs/mcp.md`, mục "Máy mobile": tool cho agent.

## Vì sao QEMU tự dựng

Lần đẩy tag `android-vm-v1.0.0` đầu tiên (2026-10-24, bản phát hành đã xoá) dùng QEMU dựng sẵn của Homebrew và
không chạy được cho người dùng. Homebrew chỉ còn dựng QEMU cho macOS 26, còn bản cho Sonoma trên runner CI không có
HVF (`-accel help` chỉ ra `tcg`). Từ đó QEMU được dựng từ mã nguồn trong `anymobile/` của repo AnyProfile Pro,
với mức macOS tối thiểu cố định, và phát qua máy chủ license cho người có Pro (`docs/anymobile-runtime.md`).

## Thành phần và nguồn

| Thành phần | Dùng cho | Nguồn gốc | Giấy phép | Đang ghim | Ghim ở đâu |
|---|---|---|---|---|---|
| Image LineageOS (gói UTM) | Android của máy ảo macOS | [jqssun/android-lineage-qemu](https://github.com/jqssun/android-lineage-qemu/releases) | GPL-3.0 (bản dựng), LineageOS theo AOSP | 23.2, build 20261019, release `v2026.10.18` | `internal/mobile/vm/install.go:37` (`ImageBuiltin`), hoặc mục `anymobile-image` trong `engines.json` |
| QEMU + EDK2 | Chạy máy ảo | [download.qemu.org](https://download.qemu.org/), dựng bởi AnyProfile | GPL-2.0 (QEMU), BSD (EDK2) | 11.1.2, macOS tối thiểu 13.0 | `anymobile/sources.lock`, `anymobile/MIN_MACOS` (repo Pro) |
| GLib, pixman, PCRE2, libffi, libfdt | Thư viện của QEMU, liên kết tĩnh | Tarball chính thức, SHA256 khớp formula Homebrew cùng bản | LGPL-2.1 (GLib), MIT, BSD | 2.90.1, 0.46.4, 10.49, 3.8.0, dtc 1.8.1 | `anymobile/sources.lock` (repo Pro) |
| scrcpy + adb | Cửa sổ điện thoại, điều khiển | [Genymobile/scrcpy](https://github.com/Genymobile/scrcpy/releases) | Apache-2.0 | 5.0.1 | `anymobile/sources.lock` (repo Pro) |
| gvisor-tap-vsock | Mạng ảo (vnet) của máy macOS | [containers/gvisor-tap-vsock](https://github.com/containers/gvisor-tap-vsock) | Apache-2.0 | v0.9.0 | `go.mod` |
| gVisor (netstack) | Stack TCP/IP của vnet | [google/gvisor](https://github.com/google/gvisor) | Apache-2.0 | `v0.0.0-20260413194555-9680d69bf798` | `go.mod` |
| DNS-over-HTTPS | DNS của máy macOS | Cloudflare `1.1.1.1` | — | `https://1.1.1.1/dns-query`, dự phòng TCP 53 | `internal/mobile/vm/vnet/dns.go:27` |
| FieldInput | Agent nhập Unicode | `tools/anyprofile-input/` | AGPL-3.0 | DEX nhúng, không cài APK | `internal/mobile/control/input.go` |
| Aurora Store | Cài nhanh kho app Google Play khi người dùng bấm "Cài Aurora Store" | [F-Droid](https://f-droid.org/packages/com.aurora.store/), mã nguồn [GitLab AuroraOSS](https://gitlab.com/AuroraOSS/AuroraStore) | GPL-3.0 | 4.8.4 (`com.aurora.store_76.apk`) | `internal/mobile/control/control.go:46-49` (URL, SHA256) |
| SocksTun | Đưa mạng LDPlayer qua proxy | [heiher/sockstun](https://github.com/heiher/sockstun/releases) | MIT | 8.0 | `internal/mobile/ldplayer/tunnel.go:23-25` (phiên bản, URL, SHA256) |
| LDPlayer 9 | Máy Android trên Windows | Người dùng tự cài từ ldplayer.net | Phần mềm đóng | Không ghim | Tìm qua registry `internal/mobile/ldplayer/find_windows.go:15`, dự phòng `C:\LDPlayer\LDPlayer9` (dòng 33) |

App bên thứ ba mà tài liệu cho người dùng gợi ý:

| App | Nguồn chính thức | Giấy phép | Nhắc ở |
|---|---|---|---|
| Aurora Store | [F-Droid](https://f-droid.org/packages/com.aurora.store/), mã nguồn [GitLab AuroraOSS](https://gitlab.com/AuroraOSS/AuroraStore) | GPL-3.0 | `docs/mobile-apps.md` (cũng có nút cài 1 chạm trong menu dòng máy) |
| F-Droid | <https://f-droid.org/F-Droid.apk> | GPL-3.0 | `docs/mobile-apps.md` |
| APKMirror | <https://www.apkmirror.com/> | — (trang tải) | `docs/mobile-apps.md` |

Link "Hướng dẫn cài app" trên trang Mobile trỏ tới `docs/mobile-apps.md` trên nhánh `master` của GitHub
(`MOBILE_APPS_GUIDE`, `frontend/src/components/api-settings.tsx:16`). Đổi tên hay chuyển file đó thì sửa hằng này.

## Bản mới đã có nhưng chưa dùng

Kiểm ngày 2026-10-24. Cập nhật bảng này mỗi lần rà phiên bản.

| Thành phần | Bản mới nhất ở nguồn | Trạng thái |
|---|---|---|
| Image LineageOS | `v2026.10.20`: LineageOS **24.0** (`UTM-VM-lineage-24.0-20261020-jqssun-virtio_arm64only.zip`) | Chưa chạy thử, chưa ghim |
| scrcpy | v5.0.1 | Đang dùng |
| SocksTun | 8.0 | Đang dùng |
| gvisor-tap-vsock | v0.9.0 | Đang dùng |

Lệnh rà nhanh:

```bash
for r in jqssun/android-lineage-qemu Genymobile/scrcpy heiher/sockstun containers/gvisor-tap-vsock; do
  gh api repos/$r/releases --jq ".[0] | \"$r \(.tag_name) \(.published_at[:10])\""
done
```

## Cập nhật từng thành phần

### Image LineageOS

1. `scripts/pin-anymobile-image.sh <tag>`: tải zip, so SHA256 với digest GitHub, chạy
   `gh attestation verify --repo jqssun/android-lineage-qemu`, in mục `engines.json` kèm hash `vda.qcow2`, `vdb.qcow2`.
2. Dựng runtime dev với image mới (`scripts/dev-anymobile-runtime.sh <dir> <zip>`) và chạy
   `ANYPROFILE_MOBILE_RUNTIME=<dir> go test -tags vmintegration -v -timeout 40m ./internal/mobile/vm/` (`TestVM`, `TestControl`).
3. Chạy lại [ma trận app](#ma-trận-app) trên image mới. Bản Android lớn (23 → 24) có thể đổi lệnh `cmd`/`settings`
   mà driver dùng: múi giờ, ngôn ngữ từng app, đồng hồ, màn hình khoá (`internal/mobile/vm/driver.go`).
4. Đạt thì thêm mục vào `engines.json`, hoặc sửa `ImageBuiltin()`. Chỉ **máy tạo sau đó** dùng image mới.
   Đĩa hệ thống của mỗi máy là lớp phủ qcow2 trên `image/<phiên bản>/vda.qcow2`
   (`internal/mobile/vm/driver.go:261`), nên máy cũ vẫn cần thư mục image cũ. App không xoá image cũ; mỗi bản
   chiếm khoảng 2,3 GB. Muốn dọn image cũ thì phải chuyển máy cũ trước (chưa có tính năng này).
5. Ghi lại vào bảng "Thành phần và nguồn" và "Bản mới đã có".

### AnyMobile runtime (QEMU, scrcpy, adb)

- Trong repo AnyProfile Pro: sửa dòng của thành phần đó trong `anymobile/sources.lock` (phiên bản, SHA256, URL).
  SHA256 đối chiếu với formula Homebrew cùng bản (`brew info --json=v2 <tên>`) hoặc digest của asset trên GitHub.
  Nâng số trong `anymobile/VERSION`.
- Dựng, kiểm và phát hành: `anymobile/README.md` của repo đó (`scripts/build.sh`, `scripts/verify.sh`, rồi
  `scripts/publish.sh`). Gói và source tar mang `LICENSE`, `THIRD-PARTY-NOTICES.md` và `share/licenses/`; thêm hay
  đổi thành phần thì cập nhật `THIRD-PARTY-NOTICES.md`.
- Kiểm trước khi phát hành: giải nén gói vào runtime sạch, chạy `TestVM` và `TestControl` như trên.
- **Bản ghi đã phát là bất biến.** `POST /admin/runtimes` từ chối (409) một version đã có, nên dựng lại cùng
  version rồi phát lần nữa là không thể: mỗi lần dựng lại phải nâng `anymobile/VERSION`. Bản 1.0.2 đang phát trên
  máy chủ license có `sha256 aa5b2e8afcdb…` (16.233.236 byte), khác bản 1.0.2 trong `anymobile/dist` ở máy này
  (`sha256 89ab50ad05dc…`, 16.238.440 byte): người dùng nhận bản trên máy chủ, còn bản local chỉ là bản dựng lại
  chưa từng phát. Lần sửa runtime kế tiếp phải là **1.0.3**, không dùng lại số 1.0.2.
- Muốn biết máy chủ đang chào bản nào và hash gì: gọi `/v1/activate` bằng một license còn hiệu lực rồi đọc
  `runtimes[]` (`engine`, `version`, `platform`, `sha256`, `size`); app lưu kết quả đã kiểm chữ ký ở `pro_state`
  trong `settings`.

### FieldInput

Khi sửa Java, dùng JDK 17, Android SDK Platform 35, Build Tools 35.0.0 và `ANDROID_HOME` hoặc `ANDROID_SDK_ROOT`. Chạy `go generate ./internal/mobile/control` rồi giữ `field_input.dex` cùng source. Build Go bình thường không cần SDK.

Helper dùng kết nối UiAutomation của Android shell và `ACTION_SET_TEXT` (API 26+). Kiểm trên từng image vì API tạo kết nối không thuộc SDK công khai. DEX tạm trong `/data/local/tmp` được dọn khi shell thoát bình thường. Không cài APK, bật dịch vụ, đổi IME, dùng clipboard hay tự gỡ bàn phím đã có. Kiểm tiếng Việt, emoji, chèn giữa chuỗi, thay thế, trường mật khẩu và IME trước/sau.

### SocksTun

Sửa URL và SHA256 ở dòng ghi trong bảng. Lấy SHA256 từ digest GitHub của asset
(`gh api repos/<repo>/releases/tags/<tag> --jq '.assets[] | .name + " " + .digest'`), không tính từ file tự tải.

- SocksTun: driver ghi thẳng `shared_prefs/SocksPrefs.xml`; khoá trong file đọc từ `Preferences.java` của bản đang
  dùng. Bản mới đổi khoá thì sửa `internal/mobile/ldplayer/tunnel.go`. Kiểm trên Windows thật: xem
  `docs/manual-testing.md`, Phần C.

### gvisor-tap-vsock, gVisor

`go get github.com/containers/gvisor-tap-vsock@<tag>` rồi `go mod tidy`. vnet dựng stack từ các khối export của thư
viện (`internal/mobile/vm/vnet`), không fork. Kiểm: `go test -race ./internal/mobile/vm/vnet/`, `govulncheck ./...`,
rồi `TestVM`.

### LDPlayer

Không ghim; LDPlayer tự cập nhật trên máy người dùng. Bản lớn mới (LDPlayer 10…) cần kiểm: khoá registry, tên và tham
số `ldconsole` (`internal/mobile/ldplayer/console.go`), cổng adb `5555 + 2×index` (dòng 86), độ phân giải tạo máy
(`internal/mobile/ldplayer/driver.go:118`, đang `1080,2400,420`).

## Ma trận app

Kết quả chạy thật trên máy mobile macOS. Chạy lại khi đổi image hay runtime, và ghi ngày.

| App | Cách cài | Kết quả | Ngày, image |
|---|---|---|---|
| TikTok `com.zhiliaoapp.musically` | Aurora Store | Cài, mở tới màn hình điều khoản. Đăng nhập chưa kiểm | 2026-10-23, 23.2.20261019 |
| YouTube `com.google.android.youtube` | Aurora Store | Mở rồi tự đóng: "requires the Google Play Store, but it is missing" | 2026-10-23, 23.2.20261019 |
| YouTube web `m.youtube.com` | Trình duyệt có sẵn | Chạy, phát video | 2026-10-23, 23.2.20261019 |
| TikTok web `tiktok.com` | Trình duyệt có sẵn | Tải được qua proxy, rồi chuyển sang `snssdk1233://` (mở app); không có app thì lỗi | 2026-10-24, 23.2.20261019 |
| Google tìm kiếm | Trình duyệt có sẵn | Proxy datacenter Mỹ: không captcha. IP nhà: có captcha | 2026-10-24, 23.2.20261019 |
| F-Droid, Aurora Store | Nút Cài app (APK) | Cài, mở, tải được kho app | 2026-10-23, 23.2.20261019 |
| DuckDuckGo | F-Droid | Cài, mở | 2026-10-23, 23.2.20261019 |

Kết quả đổi thì sửa luôn bảng "App phổ biến" trong `docs/mobile-apps.md`.

## Preset và trạng thái sạch

| Preset | RAM | CPU | Màn hình | Density |
|---|---:|---:|---|---:|
| automation | 2048 | 2 | 540×1170 | 220 |
| balanced (mặc định) | 4096 | 3 | 780×1688 | 320 |
| interactive | 4096 | 6 | 780×1688 | 320 |

Máy mới trên macOS dùng Metal. Các ghi chú QEMU và scrcpy bên dưới dành cho máy cũ.

- QEMU luôn boot ở 720×1600; `wm size` đổi màn hình sau khi Android lên. Boot ở 540×960 làm Android 16 có lúc không lên.
- Sau khi tạo máy, `mobile/devices/<id>/clean/` giữ bản sạch để `device_reset mode=hard`; đây là APFS clone, gần như không tốn chỗ.
- Máy cũ không có `clean/` thì hard reset trả `mobile_no_clean_state`; không lấy trạng thái đang dùng làm bản sạch.
- Agent mở headless; UI **Mở** vẫn mở scrcpy. Đo CPU/RAM trước và sau khi đổi preset.

## Thông số chọn bằng đo đạc

Đổi các số này thì đo lại và ghi kết quả ở đây.

| Thông số | Giá trị | Ở đâu | Lý do |
|---|---|---|---|
| Màn hình máy ảo | 720×1600, density 280 | `internal/mobile/vm/driver.go:47` | Không có GPU. Đo trên M2 khi cuộn: 1080×2400 giật 42% khung hình, CPU 322%; 720×1600 giật 16%, CPU 161% |
| RAM mặc định hiện tại | 4 GB | `internal/service/mobile.go` | Đừng suy ra số máy chạy mượt từ dung lượng RAM chia cho 4; cần đo tải đồng thời |
| Chỗ trống để tải image | 4 GB | `internal/service/mobile.go:117` | Zip 1,1 GB cộng bản giải nén 2,3 GB |
| Cổng server adb riêng | 5137 | `internal/mobile/adb/adb.go:24` | Không đụng adb của người dùng (5037) |
| Thử proxy của máy đang chạy | 2 phút, 2 lần lỗi liền mới báo | `internal/service/mobile_watch.go:14` | Mỗi lần chỉ mở một kết nối TCP tới `1.1.1.1:443` qua proxy, không tốn dung lượng đáng kể; một lần chậm không báo nhầm |
| scrcpy | 30 fps, 4 Mbps | `internal/mobile/vm/driver.go` (`showOn`) | Không GPU: hạ 60→30 cắt gần nửa công nén/giải mã, mắt gần như không thấy khác |
| Màn hình tắt khi headless | 15 giây | `applyAutomationSettings` | Không ai nhìn thì không cần vẽ; `control.wake` bật lại trước khi chụp/chạm |
| Tạm dừng máy rảnh | 2 phút | `internal/service/mobile.go` (`mobileIdlePause`) | Đo: máy chạy không cửa sổ vẫn tốn ~12% một nhân dù Android 99% rỗng (HVF/QEMU); tạm dừng còn 0%, tỉnh lại 58 ms |
| Khởi động nhanh | RAM state, ~2,5 GB/máy | `internal/mobile/vm/faststart.go` | QMP migration qua `file:`; `max-bandwidth` mặc định 128 MB/s làm 2,4 GB mất 20 s, nâng lên 8 GB/s còn 3,75 s. Không dùng `savevm` (revert đĩa) |
| Vị trí cửa sổ | `window.json` mỗi máy | `internal/mobile/vm/window_darwin.go` | CGWindowList đọc bounds không cần quyền; chỉ lưu/dùng X,Y vì bounds gồm thanh tiêu đề, dùng cả H sẽ làm cửa sổ cao dần |
| Ghi màn hình | 3 phút, 8 Mbps | `internal/service/mobile_record.go` | `screenrecord` của Android; kéo về `~/Movies/AnyProfile`, xoá bản trên máy |

## Đo Metal và MuMuPlayer trên cùng Mac

Kết quả của bản engine thử nghiệm mới, các thay đổi I/O và giới hạn so sánh: [Mobile Metal performance](mobile-metal-performance.md). Các số Metal 1.0.0 bên dưới là mốc trước khi sửa engine.

Chạy lần lượt, không cùng lúc. Test Metal dùng đĩa tạm; script MuMu yêu cầu `adb` trên PATH, ghi nhận đường dẫn bundle mới, đóng và xóa riêng bundle đó khi xong.

```bash
go test -tags avointegration ./internal/mobile/avo -run '^TestQuickstartInteractive$' -count=1 -v
ANDROID_ADB_SERVER_PORT=5141 python3 scripts/mumu-interactive-bench.py
```

- `AVO_BENCH_COLD=1`: clone bộ cài bằng APFS, bỏ bản nền Google Play **trong bản sao**, đo thời gian chuẩn bị lại. Không đo mạng từ lúc tải bộ cài trên máy trắng. Dùng `-timeout 18m`.
- `AVO_BENCH_INSTANCES=2` / `MUMU_BENCH_INSTANCES=2`: giữ máy trước mở khi tạo máy sau; cuộn Cài đặt năm lần và lấy `gfxinfo`. Chỉ dùng `4` trên máy đủ RAM/dung lượng. RSS báo cáo cho tiến trình VMM, không phải tổng áp lực bộ nhớ hệ thống.
- Điểm kết thúc: mở được Android Settings rồi gửi Home và xác nhận launcher đã nhận focus. Không lấy thời điểm cửa sổ xuất hiện. Test Metal đo driver, không gồm phân giải proxy, lưu DB, tương tác giao diện hay tải runtime.
- M2 16 GB, 3 CPU/4 GB, một cặp chạy: Metal 1.0.0 tạo + mở **14,13 s**, mở lại **13,07 s**; MuMuPlayer Pro 1.10.3 **25,91 s** và **17,49 s**. Đây không phải median hoặc cam kết hiệu năng. Ở lượt Metal khác, máy thứ hai mất **28,94 s**, `gfxinfo` báo **23/85 khung hình giật** khi cuộn so với **11/152** khi chỉ mở một máy. Trong cùng kịch bản MuMu báo 0/170 và 0/168; tạo máy thứ hai mất 12,77 s. Đây là workload nhỏ, chưa chuẩn hóa DPI và thời điểm tác vụ nền giữa hai engine. Không đánh đồng khung hình ứng dụng Settings với FPS toàn bộ engine.
- Bản clone sạch cache Google Play của Metal: chuẩn bị nền **54,23 s** (bộ cài Android và zip Google Play đã có trên máy); sau đó tạo + mở **15,07 s**, mở lại **12,00 s**.

Trước khi tuyên bố ngang MuMu: đo từ nút bấm trên bản đóng gói, cùng độ phân giải và workload, ít nhất 5 lượt/máy; ghi median, lượt chậm nhất, áp lực bộ nhớ, crash/treo, cả trường hợp 2–4 máy trên phần cứng phù hợp. Kiểm riêng Windows/LDPlayer.

## Đo QEMU cũ

```bash
make mobile-bench            # 3 lần, ghi build/mobile-bench/bench.csv
RUNS=1 make mobile-bench     # một lần cho nhanh
```

Bench tạo máy `Bench — …` trong thư mục tạm, chạy headless, đo rồi xoá; không đụng máy của người dùng. Số trên M2
(16 GB), image 23.2.20261019, một lần chạy ngày 01/11/2026:

| Chỉ số | Số đo | Ghi chú |
|---|---:|---|
| Tạo máy | 35,8 s | gồm lần boot đầu |
| Boot headless | 26,4 s | adb sẵn sàng |
| CPU lúc rảnh, chưa tạm dừng | 10,8–12,6% một nhân | Android gần như rỗng (396% idle): đây là chi phí QEMU/HVF, không phải app |
| CPU lúc tạm dừng | 0% | QMP `stop` |
| Tỉnh dậy | 58 ms | QMP `cont` + adb trả lời |
| Chụp màn hình | 93–228 ms | có đánh thức màn hình trước |
| Dừng máy | 2,3–5,1 s | |
| Đĩa mỗi máy | 2,1 GB | sau lần boot đầu; +2,5 GB nếu bật khởi động nhanh |
| RAM host (RSS) | 0,6–2,5 GB | dao động theo trang RAM Android chạm; đỉnh ~2,9 GB |

Đã thử và loại: `taskpolicy -b` (background QoS) làm máy chậm hẳn — dừng 21 s thay vì 2,5 s, chụp 668 ms — nên bỏ.
Hạ từ 4 xuống 2 vCPU cũng không giảm CPU rảnh (11,9%), nên không đổi preset.

### Khởi động nhanh

```bash
make mobile-faststart
```

Tạo máy, đặt một property chỉ sống trong RAM, đóng/mở 5 lần, rồi xoá state để chứng minh cold boot mất property.
Số trên M2 ngày 01/11/2026: lưu 3,75 s (2,5 GB), mở lại 2,6–4,4 s (5/5 lần), cold boot 27,8 s. Snapshot chỉ hợp lệ
với đúng runtime, image, RAM/CPU/màn hình và mtime của đĩa; restore/reset/backup hoặc crash đều làm nó mất hiệu lực.

## Những gì cố ý không làm

Ghi lại để lần cập nhật sau không phải bàn lại:

- **Không đóng gói Google Play / GApps:** không được phép phân phối lại, và máy cài kiểu này bị Play Protect đánh
  dấu "chưa chứng nhận". Người dùng tự cài app qua Aurora Store hay F-Droid.
- **Không root, không Magisk, không giả thông tin thiết bị, không giấu dấu vết máy ảo.** Lời giới thiệu sản phẩm
  chỉ hứa "máy Android riêng, proxy riêng, không rò IP".
- **Không vượt captcha.**
- **GPU (virgl) để sau:** cách tăng tốc lớn nhất, nhưng cần dựng QEMU có virglrenderer và kiểm lại toàn bộ.
