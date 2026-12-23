# AnyAndroid Lite - Phase 02 AOSP Build Kit

Bộ script độc lập để chạy trên máy build **Linux x86-64** (ví dụ AWS EC2 `m7i.8xlarge` 32 vCPU / 128 GiB RAM + 800 GiB gp3 SSD, hoặc `c7i.8xlarge`) ngay khi credit AWS Activate được duyệt.

## Nguyên tắc an toàn
- Không mang source `pro/`, khóa ký sản phẩm, GMS hay dữ liệu QA lên máy build.
- Chỉ dùng AOSP công khai (`android-17.0.0_r1`), khóa cứng SHA vào `manifest.pinned.xml`.
- Build tuần tự 4 biến thể tách biệt (`B0`, `D`, `U`, `DU`). Dùng thư mục build mới cho mỗi lần build lại; không ghi đè artifact hoặc đổi manifest giữa các biến thể. RRO và bảo mật phải kiểm trên guest thật.

## Cách chạy trên Linux x86-64
```bash
# Cài phụ thuộc cơ bản trên Ubuntu 22.04/24.04
sudo apt-get update && sudo apt-get install -y \
  git-core gnupg flex bison build-essential zip curl zlib1g-dev \
  libc6-dev-i386 x11proto-core-dev libx11-dev lib32z1-dev libgl1-mesa-dev \
  libxml2-utils xsltproc unzip fontconfig python3 repo

# Chạy build control B0 trước (khuyến nghị), sau đó D / U / DU
WORK_DIR=/mnt/aosp VARIANTS="B0" bash build-lite.sh
WORK_DIR=/mnt/aosp VARIANTS="D U DU" bash build-lite.sh
```

## Kiểm tra sau khi tải artifact về Mac
1. Đối chiếu checksum: `shasum -a 256 -c SHA256SUMS` trong từng thư mục biến thể (`B0`, `D`, `U`, `DU`).
2. Chỉ chẩn đoán trên QA riêng, không GMS, với `--selinux enforcing`. VMM chưa xác minh chuỗi chữ ký AVB nên từ chối `--verified-boot locked`. Trạng thái `orange/unlocked` không đạt cổng nghiệm thu bảo mật. Không dùng dữ liệu thật.
3. Xác nhận overlay có hiệu lực trên guest:
   - `getenforce` trả `Enforcing`
   - `cmd overlay lookup android android:bool/config_localDisplaysMirrorContent` (`false` trên `D`/`DU`)
   - `cmd overlay lookup android android:bool/config_multiuserVisibleBackgroundUsers` (`true` trên `U`/`DU`)
   - `cmd overlay lookup android android:bool/config_multiuserVisibleBackgroundUsersOnDefaultDisplay` (`false` trên mọi biến thể)
   - `cmd user is-visible-background-users-supported` (`true` trên `U`/`DU`)

## Kiểm tra cục bộ

- Từ thư mục này, chạy `python3 ../reports/checks/test_lite_tools.py` để thử đóng gói bằng dữ liệu giả và kiểm tra sampler trên macOS. Không tải AOSP.
- Với probe riêng cho Lite, chỉ dùng runtime QA mới ở `~/AnyMobileQA/lite/avo` của user QA. Đặt `LITE_QA_SHA256` khi chạy `build-stock.sh` bằng digest cây đã duyệt theo `checkLabTree` (không phải hash zip). Probe sẽ yêu cầu SELinux Enforcing. Không đặt biến này khi kiểm stock; giữ nguyên pin stock.
- Đo bằng `measure-footprint.py --pids PID1,PID2,PID3 --expected-procs 3 --duration 120`. Liệt kê cả helper. Khi tính phần tăng của app chính, thêm PID app, tăng số tiến trình và truyền `--app-baseline-mib` đã đo. Không so sánh các lượt khác tập tiến trình ngoài thiết kế.
