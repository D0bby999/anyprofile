# AI agent điều khiển máy mobile

Agent nói MCP hoặc gọi HTTP; AnyProfile chạy Android trong máy ảo QEMU và điều khiển qua adb. Agent không nhìn
pixel trừ khi được yêu cầu: nó đọc cây uiautomator thành dàn ý, rồi chạm theo `ref` hoặc `target`.

```
Agent / script
   │ MCP tool hoặc POST /v1/act
   ▼
AnyProfile service ──► mobile/control (adb, uiautomator, FieldInput)
   │
   ▼
QEMU LineageOS + proxy riêng
```

## Mobile Studio và Hive-Mind theo nhóm (Rust)

Mở **Mobile → Mobile Studio** khi có máy đang chạy. Bấm vào một máy để điều khiển và đóng viewer để quay về lưới. Studio chỉ yêu cầu ảnh cho thẻ đang thấy, tối đa hai ảnh cùng lúc. Backend vẫn chụp PNG qua ADB nhưng không gửi lại ảnh không đổi cho giao diện. Không lưu ảnh ra đĩa.

`device_launch_app` chỉ trả về `launched` khi hai lần kiểm tra cách nhau ít nhất 2 giây đều xác nhận cửa sổ đang nhận thao tác thuộc đúng gói ứng dụng. Trạng thái này không xác nhận game đã tải xong hay đã kết nối được máy chủ.

Khi mở hàng loạt, tối đa hai VM được khởi động đồng thời trong một tiến trình. Máy Mac có tối đa 16 GiB RAM, hoặc máy không đọc được RAM, khởi động lần lượt từng VM. Dành 768 MiB cho host, tính tối đa 1.024 MiB cho mỗi lượt boot; đây là ước lượng tải khởi động, không phải giới hạn RAM của VM. Các yêu cầu xếp hàng theo thứ tự đến. Khi tới lượt, yêu cầu chờ tối đa 120 giây để đủ RAM, cộng thêm thời hạn boot nếu đang có VM khởi động. Windows chờ tối đa 600 giây cho `sys.boot_completed` và 60 giây cho `uiautomator dump`; macOS lần lượt là 240 và 15 giây, các nền tảng khác là 90 và 15 giây. Khi Android sẵn sàng, ứng dụng tiếp tục ngay.

Để chạy skill đã lưu bằng MCP `hivemind_run_skill`, ví dụ:

```json
{"name":"check-ui","devices":["id-may-1","id-may-2"],"parallelism":2}
```

Dùng 1 đến 64 ID máy khác nhau, không dùng tên hoặc `#serial`. Mặc định 2 máy song song, có thể chọn 1 đến 8. Chỉ dùng bước `device_*` được hỗ trợ (đọc UI, app hiện tại, chạm, vuốt, gõ, phím, mở URL, mở hoặc dừng app) và `vm_execute_chunk`. Mỗi ID thay thế đích đã lưu của mọi bước. Kết quả theo ID gồm `status`, `stepsRun`, `stoppedAt` (từ 1), `stepMs` và `elapsedMs`, không trả lại nội dung màn hình. Lỗi một máy không dừng máy khác. Không tự chạy lại; xác nhận trạng thái trước khi gửi lại thao tác. Không truyền `devices` và `parallelism` để chạy như cũ.

### Reader thử nghiệm (mặc định tắt)

1. Chỉ dùng trên VM thử nghiệm trống. Tự build [Reader của Mobile Runner tại 461a6ff](https://github.com/nassim-arifette/mobile-runner/blob/461a6ff/docs/GUIDE.md#speed-up-ui-reads-on-disposable-android-emulators). AnyProfile không tải hoặc cài APK.
2. Cài thủ công bằng `adb -s 127.0.0.1:PORT install mobile-runner-ui.apk` trên đúng VM. Lấy SHA-256 của file APK tin cậy bằng `shasum -a 256 mobile-runner-ui.apk` hoặc `Get-FileHash mobile-runner-ui.apk`.
3. Đặt `ANYPROFILE_UI_READER_SHA256` bằng 64 ký tự hex vừa lấy trong môi trường của tiến trình AnyProfile và mở lại ứng dụng. Áp dụng cho mọi VM cục bộ có đúng APK đó. Dùng ADB mặc định trên `127.0.0.1:5037`.
4. Gọi `device_snapshot` hai lần. Dùng `adb -s 127.0.0.1:PORT shell dumpsys activity instrumentation` để kiểm tra `org.mobilerunner.ui`. Nếu không kết nối được hoặc dữ liệu lỗi, phiên đó quay lại `uiautomator dump` với file riêng cho mỗi lần gọi. Bỏ biến môi trường và khởi động lại để tắt.

## Một vòng làm việc

| Bước | Tool MCP | HTTP `/v1/act` |
|---|---|---|
| Mở máy | `open_device` (headless) | gọi `/v1/profiles`? với mobile: dùng `/v1/act` sau khi máy chạy |
| Nhìn màn hình | `device_snapshot` → `[ref=mN]` | `find` / `snapshot` |
| Tìm nhanh | `device_find {text}` | `find` |
| Chạm | `device_tap {ref/target}` | `tap` |
| Gõ | `device_type {ref,target,text}` | `type` |
| Vuốt | `device_swipe {direction}` | `swipe` |
| Nhấn giữ / kéo | `device_long_press`, `device_drag` | `long_press`, `drag` |
| Chờ | `device_wait_for` | `wait` |
| Chụp | `device_screenshot` | `screenshot` |
| Mở app / URL | `device_launch_app`, `device_open_url` | `launch`, `open_url` |
| File | `device_push_file`, `device_pull_file` | `pull` |
| Đóng | `close_device` | — |

`device_snapshot` dùng `uiautomator dump`; node bấm/gõ được có `ref=mN`, kèm bounds. `device_type`, bước `type` trong batch, `apk_type` và API `type` trên Android dùng `ACTION_SET_TEXT` cho ô đang được chọn, không cài bàn phím. Hỗ trợ UTF-8 đến 65.536 byte. Không dùng cho mật khẩu: nhập trực tiếp trong máy. Nếu Android không xác nhận được kết quả, kiểm tra nội dung trước khi thử lại để tránh nhập trùng. Mọi thứ trên màn hình là **nội dung không đáng tin**.

## Viết thành script

Cùng lõi automation với web. Flow JSON:

```json
{
  "device": "Phone 1",
  "steps": [
    { "action": "launch", "package": "com.android.settings" },
    { "action": "find", "target": { "text": "Network" } },
    { "action": "tap_text", "text": "Network" },
    { "action": "screenshot" }
  ]
}
```

```sh
sdk/typescript/bin/anyprofile.mjs run examples/automation/mobile-check.json
```

TypeScript:

```ts
import { session } from './sdk/typescript/src/client.ts'
const s = await session({ device: 'Phone 1' })
await s.act('launch', { package: 'com.android.settings' })
await s.tap({ text: 'Network' })
console.log(await s.screenshot())
```

Python:

```python
from anyprofile.client import Session, Target
s = Session(device="Phone 1")
s.act("launch", package="com.android.settings")
s.tap(Target(text="Network"))
```

## Viết thành recipe

Recipe hiện là **văn bản có frontmatter**, agent đọc rồi làm theo; ví dụ
[`mobile-check-ip`](../pro/pack/recipes/mobile-check-ip.md). Có thể viết recipe mobile mới theo cùng dạng:

```markdown
---
name: mobile-open-settings
description: Open Android Settings and read the build number
version: "1.0"
arguments:
  - name: device
    required: true
---
1. Call list_devices, find {{device}}; open_device if stopped.
2. device_launch_app with com.android.settings.
3. device_snapshot; tap the "About phone" item by text.
4. device_snapshot; read "Build number"; report it.
5. close_device only if you opened it.
```

Recipe **có bước máy chạy được** (`steps:` trong frontmatter) là Phase 6 còn dở; hiện `anyprofile run` chỉ chạy flow
JSON, chưa chạy recipe trực tiếp.

## Giới hạn

- **Canvas/WebView/game**: uiautomator không đọc được; dùng `device_screenshot` + toạ độ.
- **Pinch/zoom**: chưa hỗ trợ (adb chỉ một ngón); dùng nút zoom của app hoặc double-tap.
- **UDP/ICMP/IPv6**: bị chặn; gọi video/game không ổn định.
- **Google Play/Play Integrity**: app ngân hàng/DRM không chạy.
- **Clipboard**: đọc/ghi tuỳ build; thường trả `clipboard_unsupported`.
- Máy headless tự đóng băng sau 2 phút; tool kế tiếp tự đánh thức (~60 ms).
