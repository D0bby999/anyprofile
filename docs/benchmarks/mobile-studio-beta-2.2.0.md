# AnyProfile 2.2.0-beta.1: kiểm tra tích hợp AnyVMM

Mac ARM64, 16 GiB, Android 12, mỗi VM 2 vCPU và 2048 MiB, headless. Dữ liệu và DB tạm, không dùng profile có sẵn. Đo mã Rust bằng `cargo test`, không phải bản release. Tắt Reader và thư mục chia sẻ. Mỗi dòng là một lần chạy thành công, không phải trung bình.

| VM | Cả nhóm boot (s) | Lấy preview cả nhóm (ms) | Hive-Mind (ms) | Snapshot máy đầu (ms) | RSS VMM cao nhất (MiB) | CPU VMM đỉnh (%) |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 20,34 | 796 | 96 | 7056 | 3458 | 186 |
| 3 | 52,59 | 3593 | 322 | 2136 | 5835 | 382 |
| 5 | 97,38 | 5933 | 1549 | 3906 | 5017 | 468 |

Thời gian boot tính cả chờ lượt đến `sys.boot_completed`. Preview chỉ đo backend tạo ảnh, không gồm render. Matrix chạy `device_current_app` và một bước chờ 10 ms qua MCP dispatcher, kèm một ID offline để kiểm tra cô lập lỗi. Không thử thao tác ghi. Lấy mẫu RSS và CPU qua `ps` cách khoảng 0,5 giây, cộng các tiến trình VMM. RSS có thể đếm trùng vùng chia sẻ, không phải tổng RAM hệ thống. CPU có thể vượt 100% khi dùng nhiều lõi.

Lượt đầu 1 VM: UIAutomator trả `null root` khi UI chưa sẵn sàng. Đã thêm retry chỉ cho lỗi này và test hồi quy. Lượt đầu 5 VM: timeout Android boot, RSS đỉnh 6174 MiB, CPU 426%. Lượt thứ hai qua sau khi bổ sung log, chưa chứng minh lỗi đã hết. Sau mỗi lần thử không còn tiến trình AnyVMM. Bỏ qua 10 VM do giới hạn ổ đĩa. Chưa đo v2.1.3 trong cùng điều kiện, không kết luận tăng tốc.

Chạy lại trên máy thử có runtime sẵn, đủ RAM và ổ đĩa, bắt đầu với một VM:

```sh
ANYPROFILE_AVO_DIR="$HOME/Library/Application Support/AnyProfile/mobile/avo" ANYPROFILE_AVO_DISABLE_SHARED_DIR=1 QA_VM_COUNT=1 cargo test --locked -p api-server --lib anyvmm_mobile_smoke -- --ignored --nocapture
```

Test in thời gian; lấy mẫu tài nguyên bằng công cụ host riêng. Chưa kiểm chứng Reader thật, Windows, hoặc giao diện desktop bằng mắt. Chỉ dùng beta nội bộ.
