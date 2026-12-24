# AnyProfile v2.0 Realtime Multi-VM Benchmark: 5x Lords Mobile (macOS Apple Silicon 16 GiB)

- **Ngày đo:** 2026-12-23
- **Môi trường:** macOS Apple Silicon (16 GiB RAM), `/Applications/AnyProfile.app` v2.0.0 + `avo-vmm` (Android 12.1 + MindTheGapps + NEON SIMD Inverted HUD Masking + VirtIO `MT_TOOL_PALM` `ACTION_CANCEL`)
- **Đối tượng đo:** 5 tài khoản độc lập `LordsMobile #1` -> `LordsMobile #5` (`com.igg.android.lordsmobile` v2.211, màn hình xoay ngang `1170x540`) chạy đồng thời
- **AI Controller:** `/gemini2` qua `gemini-app2api` ở 2 chế độ:
  - **System-2 (suy luận sâu):** `gemini-neon` (`thinking_level: 2`) cho lập kế hoạch / chẩn đoán
  - **System-1 (phản xạ realtime):** `gemini-helium` (`thinking_level: 0`) cho vòng điều khiển game 5 máy song song
- **Dữ liệu gốc:** `lords_5acc_realtime_result.json`

---

## 1. Kết quả hoàn thành game thực tế (5/5 tài khoản)

Tất cả **5/5 tài khoản** boot thành công, kết nối SHM perception trực tiếp (**6/6 HUD zones** trên mỗi VM), vượt qua popup `"Game Update"` và hoàn tất phần trailer/intro để vào bản đồ 3D Vương quốc (Turf):

| Tài khoản | VM ID | SHM Live `seq` / Zones | Trạng thái cuối (xác nhận qua ảnh chụp) |
| --- | --- | ---: | --- |
| `LordsMobile #1` | `1d6d2806e71aae0b` | `840` / `6/6` | Vào thành chính, mở nhiệm vụ **Monster Invasion** (`Upgrade 2 Defense Tower 1/2 -> Go`) |
| `LordsMobile #2` | `56cabe47dd44cde2` | `1,690` / `6/6` | Vào thành chính (`2,517` Might, `VIP 2`), nhận thưởng **Collect: Construct Defense Tower** |
| `LordsMobile #3` | `4c598b717faddfdb` | `1,161` / `6/6` | Vào bản đồ 3D đã xây 2 tháp phòng thủ, qua màn cắt cảnh |
| `LordsMobile #4` | `32e86b7efad68b31` | `1,277` / `6/6` | Thắng trận mở màn (**Victory**, `0/28`), chờ bấm **Return to Turf** |
| `LordsMobile #5` | `0fcfbc4d33921005` | `1,290` / `6/6` | Vào thành chính, mở nhiệm vụ **Monster Invasion** (`Upgrade 2 Defense Tower 1/2 -> Go`) |

---

## 2. So sánh hiệu năng, Token và Chi phí (5 acc chạy song song)

| Chỉ số | Kiến trúc cũ (5 agent riêng, turn-based) | Kiến trúc mới: System-2 Batch (`gemini-neon`, `t=2`) | Kiến trúc mới: System-1 Realtime (`gemini-helium`, `t=0`) | Nhận xét |
| --- | ---: | ---: | ---: | --- |
| **Độ ổn định boot 5 VM** | 3/5 (acc #3 & #5 lỗi boot) | **5/5** (`62.9s` staggered) | **5/5** (`19.9s` re-attach / `43.6s` cold staggered) | Staggered boot + dọn orphan browser giải quyết triệt để |
| **Độ trễ 1 vòng LLM cho cả 5 máy** | ~15 - 30s / máy x 5 | `29.6s` / vòng (có rủi ro timeout 120s) | **`8.82s` / vòng** (`~1.76s` / máy) | System-1 nhanh hơn **3.4x** và không bị nghẽn suy luận |
| **Token tiêu thụ (phiên ~5 phút)** | ~55,000 tokens | `13,273` tokens (6 vòng) | **`32,627` tokens** (16 vòng: `29,348` in + `3,279` out) | Hoàn thành 16 vòng liên tục cho cả 5 acc |
| **Quy đổi tokens / giờ (5 acc)** | `663,000` tokens/giờ | `152,066` tokens/giờ (**-77.1%**) | **`363,022` tokens/giờ** (**-45.2%**) | Gộp 5 ảnh 640px vào 1 request duy nhất |
| **Chi phí ước tính (giá API)** | ~\$1.35 - \$1.50 / giờ | ~\$0.31 / giờ | **~\$0.06 / giờ** (~\$0.005 cho phiên 5 phút này) | Rẻ hơn **>20x** khi chạy System-1 (hoặc **\$0** với gói Pro qua `gemini-app2api`) |
| **Hive-Mind Skill Compile** | Không có | Có | **`3de988101c6dc37f`** (20 bước, v6, compile `543.8 ms`) | Sẵn sàng phát lại 0-token cho các tài khoản mới |

---

## 3. Thông số tài nguyên máy Mac 16 GiB khi chạy đồng thời 5 VM 3D

Đo trực tiếp qua `ps -axo pid,rss,pcpu,command` trên 5 tiến trình `avo-vmm` đang render 3D Lords Mobile liên tục (không còn browser chạy ngầm chiếm RAM):

| Thời điểm đo | Số VM `avo-vmm` | Tổng RAM 5 VM | Trung bình RAM / VM | Tổng CPU 5 VM |
| --- | ---: | ---: | ---: | ---: |
| Round 2 (Loading game) | `5` | `7,987.1 MB` (~7.80 GiB) | `1,597.4 MB` | `245.1%` |
| Round 5 (Vào thành) | `5` | `6,908.7 MB` (~6.75 GiB) | `1,381.7 MB` | `237.8%` |
| Round 10 (Chiến đấu & 3D) | `5` | `6,354.6 MB` (~6.21 GiB) | `1,270.9 MB` | `593.5%` |
| Cuối Round 16 (5/5 trong game) | `5` | **`5,708.0 MB` (~5.57 GiB)** | **`1,141.6 MB` (~1.14 GiB)** | `650.8%` (`115.5% - 144.7%` / VM) |

*Ghi chú: 5 cửa sổ `anyprofile-view` tiêu thụ thêm tổng cộng ~`171.5 MB` (~`34 MB` / cửa sổ). Không xảy ra OOM hay Jetsam kill trong suốt phiên chạy.*

---

## 4. Các lỗi thực tế phát hiện và đã vá trong đợt benchmark này

1. **SHM `vm_subscribe_events` trả `seq=0, zone_hashes={}`:**
   - Nguyên nhân: `EnsureSession` trong `internal/mobile/realtime/hub.go` chưa gọi `ring.Start(context.Background())` và `shmring_darwin.go` chưa đọc frame khởi tạo ngay sau `ensureSHMMapped`.
   - Đã vá: thêm `ring.Start` + đọc frame khởi tạo + warmup 250 ms -> xác nhận live `seq=840..1690`, `6/6` zones trên cả 5 VM.
2. **Tọa độ chạm `RawTouch` cho `avo-vmm`:**
   - Nguyên nhân: `avo-vmm` `touch 0 <id>:<x>:<y>` dùng thang VirtIO `0..32767`, trong khi `RawTouch` gửi nguyên tọa độ pixel.
   - Đã vá: quy đổi pixel -> `0..32767` trong `internal/mobile/avo/driver.go` (`RawTouch`).
3. **Browser `ModeAgent` chạy ngầm gây rò rỉ RAM trên máy 16 GiB:**
   - Đã vá: tự động đóng browser headless `ModeAgent` sau 10 phút không hoạt động (`internal/launcher/launcher.go`) và tự dọn tiến trình headless mồ côi khi khởi động lại app (`internal/launcher/adopt.go`).
4. **Phân tách System-1 vs System-2 cho điều khiển game realtime:**
   - Không dùng `thinking_level: 2` (`gemini-neon`, 17-120s/vòng) trong vòng lặp phản xạ game; dùng `gemini-helium` (`thinking_level: 0`, ~8.8s/vòng cho cả 5 acc, không timeout).
