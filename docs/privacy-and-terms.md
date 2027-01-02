# Privacy and terms / Quyền riêng tư và điều khoản

Last updated / Cập nhật: 2027-01-02

## English

### What AnyProfile stores

Everything stays on your computer:

- the database (profiles, proxies without passwords, settings, launch history with exit IPs) and one browser
  folder per profile, under `~/Library/Application Support/AnyProfile` (macOS) or `%APPDATA%\AnyProfile` (Windows);
- proxy passwords, account passwords, 2FA secrets, cookie keys and the local API token, in an encrypted file
  (`secrets.vault`) in the same folder; its key is in the macOS Keychain or Windows Credential Manager.
- with AnyProfile Pro, each mobile device's Android 12.1 virtual machine disks and its backups, in the `mobile`
  folder of the same local data directory (on both macOS Apple Silicon and Windows WHPX).
- a backup you make (Settings → Backup) is a file where you save it, holding all of the above, encrypted with the
  password you choose (Argon2id, AES-256-GCM). We cannot open it or recover a forgotten password.

Core AnyProfile works 100% locally with no account required. `pro.anytools.world` is contacted only if you
opt into AnyProfile Pro (Google sign-in or license key) or explicitly press Send feedback.

### What AnyProfile sends, and where

- **Through each profile's proxy:** what the browser loads, and the exit checks (ipinfo.io, ipwho.is, ipify.org)
  that show the proxy's IP, country and timezone.
- **Directly:** the browser engine download from GitHub Releases on first use or when you download another
  version, and, when updates are on, one request a day to GitHub for `latest.json`, which also lists the engine
  versions AnyProfile offers; when it names a newer AnyProfile, the new version is downloaded from GitHub Releases
  in the background, ready to install. That request carries no identifier beyond what any web request
  carries (your IP address and the app version in the User-Agent).
- **When you click a partner link:** a provider under Proxies → Buy proxies, or an app on the Creator tools page,
  opens in your default browser, not in a profile. Some are referral links, so AnyProfile may earn a commission
  and you pay the same price; PostClaw links carry `utm_source=anyprofile`. The list and the logos ship with
  the app, and AnyProfile itself sends nothing about the click.
- **When you click a donate button** (Settings → Support AnyProfile): GitHub Sponsors or a Stripe payment page
  opens in your default browser, and that service takes the payment under its own privacy policy. Card
  donations go to Cassau, LLC, the company behind AnyProfile and PostClaw. AnyProfile sends nothing about it.
- **Mobile devices (AnyProfile Pro):** everything a device sends goes through its proxy, DNS included (DNS over
  HTTPS to Cloudflare's 1.1.1.1, through the proxy). Pressing Download on the Mobile page fetches the signed
  Android 12.1 virtual machine runtime and system image from AnyProfile's release storage. AnyProfile sends
  nothing about the device itself anywhere.
- **AnyProfile Pro, only if you buy it or enter a key** (Settings → AnyProfile Pro): Buy opens the payment
  page of pro.anytools.world in your default browser; Stripe takes the payment under its own privacy policy.
  While that page is open, the app asks the server every 5 seconds (for up to 30 minutes) whether the purchase it
  started is paid, with a random one-time code. With a key, once a day the app sends the key, a random install
  id made on this computer (nothing from its hardware), the Pro pack's and the app's version and the operating
  system, and downloads a newer signed pack when there is one. Nothing about profiles, mobile devices, proxies,
  cookies or sites. Without a key the app sends none of this. Pro includes mobile devices; when it lapses, your
  devices and their data stay, but they cannot be opened or created until it is renewed.
- **When you connect an AI agent (MCP):** the agent reads the pages you let it work on, and sends what it reads
  to its own model provider (Anthropic for Claude Code, for example). AnyProfile sends nothing for it; the log
  records which tool ran on which profile or mobile device, never page or screen content or typed text. An agent can upload only the files
  you put in AnyProfile's uploads folder.
- **When you explicitly send feedback** (Sidebar → Send feedback, or Settings → Help & Feedback): AnyProfile sends
  the category, message, optional rating and reply email, app version, OS, current page and a random installation ID
  to `pro.anytools.world/v1/feedback`. The server stores a hash of the installation ID. When signed in, feedback
  is linked to your account and license even if you clear the reply email. Diagnostics are included only if you opt in.
- **Nothing else.** No analytics, no crash reports, no telemetry. Settings → Help & Feedback → Copy diagnostics only fills
  your clipboard; you decide where to paste it.

### Terms

- AnyProfile is free software under the GNU AGPL v3 or later, provided **as is, without any warranty**
  (sections 15–16 of the license).
- You are responsible for following the terms of every site and platform you use with it, and the law where you
  live. Many platforms limit how many accounts one person may run; AnyProfile does not change those rules.
- Do not use AnyProfile for fraud, spam, ban evasion, or to access accounts that are not yours.
- A mobile device is Android 12.1 running in a local virtual machine (Hypervisor.framework on macOS, WHPX on
  Windows), not a physical phone, and apps can tell. AnyProfile does not hide that, and does not promise that an
  account on it will not be limited.
- Keep backups of what matters (Settings → Backup). A lost Keychain or Credential Manager entry can sign a profile
  out of every site, and so can a lost backup password.

## Tiếng Việt

### AnyProfile lưu gì

Mọi thứ nằm trên máy của bạn:

- cơ sở dữ liệu (profile, proxy không kèm mật khẩu, cài đặt, lịch sử mở kèm IP ra) và một thư mục trình duyệt cho
  mỗi profile, trong `~/Library/Application Support/AnyProfile` (macOS) hoặc `%APPDATA%\AnyProfile` (Windows);
- mật khẩu proxy, mật khẩu tài khoản, khoá 2FA, khoá cookie và token của API trên máy, trong một file mã hoá
  (`secrets.vault`) cùng thư mục; khoá của file nằm trong Keychain của macOS hoặc Windows Credential Manager.
- với AnyProfile Pro, đĩa máy ảo Android 12.1 của từng máy mobile và bản sao lưu của nó, trong thư mục `mobile`
  ngay trong thư mục dữ liệu cục bộ (cả trên macOS Apple Silicon và Windows WHPX).
- bản sao lưu bạn tạo (Cài đặt → Sao lưu) là một file nằm nơi bạn chọn, chứa tất cả những thứ trên, mã hoá bằng mật
  khẩu bạn đặt (Argon2id, AES-256-GCM). Chúng tôi không mở được file đó và không lấy lại được mật khẩu đã quên.

AnyProfile bản lõi chạy 100% cục bộ và không yêu cầu tài khoản. Máy chủ `pro.anytools.world` chỉ được kết nối khi
bạn chủ động dùng AnyProfile Pro (đăng nhập Google hoặc nhập license key) hoặc bấm Gửi góp ý.

### AnyProfile gửi gì, đi đâu

- **Qua proxy của từng profile:** những gì trình duyệt tải, và các lần kiểm IP ra (ipinfo.io, ipwho.is,
  ipify.org) để biết IP, nước và múi giờ của proxy.
- **Đi thẳng:** tải engine trình duyệt từ GitHub Releases ở lần đầu hoặc khi bạn tải một phiên bản khác, và khi bật
  tự kiểm tra cập nhật, mỗi ngày một lần hỏi GitHub file `latest.json`, file này cũng liệt kê các phiên bản engine
  AnyProfile cung cấp; khi có AnyProfile mới hơn, bản mới được tải ngầm từ GitHub Releases để sẵn sàng cài. Yêu
  cầu này không mang định danh nào ngoài những gì mọi yêu cầu web đều có
  (địa chỉ IP của bạn và phiên bản app trong User-Agent).
- **Khi bạn bấm link đối tác:** nhà cung cấp trong Proxy → Mua proxy, hoặc ứng dụng ở trang Công cụ cho creator,
  mở trong trình duyệt mặc định, không mở trong profile. Một số là link giới thiệu, nên AnyProfile có thể nhận hoa
  hồng, giá bạn trả không đổi; link PostClaw mang `utm_source=anyprofile`. Danh sách và logo nằm sẵn trong app,
  và AnyProfile không tự gửi gì về lượt bấm.
- **Khi bạn bấm nút ủng hộ** (Cài đặt → Ủng hộ AnyProfile): GitHub Sponsors hoặc trang thanh toán Stripe mở trong
  trình duyệt mặc định, và dịch vụ đó xử lý thanh toán theo chính sách riêng của họ. Ủng hộ bằng thẻ chuyển đến
  Cassau, LLC, công ty đứng sau AnyProfile và PostClaw. AnyProfile không gửi gì về việc này.
- **Máy mobile (AnyProfile Pro):** mọi thứ máy gửi đi đều qua proxy của nó, kể cả DNS (DNS qua HTTPS tới 1.1.1.1
  của Cloudflare, đi qua proxy). Nút Tải về ở trang Mobile tải bộ chạy máy ảo Android 12.1 và system image từ kho
  phát hành của AnyProfile. AnyProfile không gửi gì về chính chiếc máy đi đâu cả.
- **AnyProfile Pro, chỉ khi bạn mua hoặc nhập key** (Cài đặt → AnyProfile Pro): nút Mua mở trang thanh toán
  của pro.anytools.world trong trình duyệt mặc định; Stripe xử lý thanh toán theo chính sách riêng của họ. Trong
  lúc chờ, app hỏi máy chủ mỗi 5 giây (tối đa 30 phút) xem lần mua do app bắt đầu đã trả chưa, kèm một mã dùng
  một lần ngẫu nhiên. Khi có key, mỗi ngày một lần app gửi key, một mã máy ngẫu nhiên tạo trên máy này (không lấy
  từ phần cứng), phiên bản gói Pro và phiên bản app, hệ điều hành, và tải gói mới có chữ ký khi có. Không gửi gì
  về profile, máy mobile, proxy, cookie hay trang web. Không có key thì app không gửi gì trong số này. Pro gồm cả
  máy mobile; khi Pro hết hạn, máy và dữ liệu vẫn còn nhưng không mở hay tạo được cho tới khi gia hạn.
- **Khi bạn kết nối một AI agent (MCP):** agent đọc các trang bạn cho nó làm việc, và gửi những gì nó đọc lên nhà
  cung cấp mô hình của chính nó (ví dụ Anthropic với Claude Code, OpenAI với Codex). AnyProfile không gửi gì cho việc này; log chỉ ghi
  tool nào chạy trên profile hay máy mobile nào, không bao giờ ghi nội dung trang, màn hình hay chữ đã gõ. Agent chỉ upload được các file
  bạn đặt vào thư mục uploads của AnyProfile.
- **Chỉ khi bạn chủ động gửi góp ý** (Thanh bên → Gửi góp ý, hoặc Cài đặt → Trợ giúp & Góp ý): AnyProfile gửi loại
  góp ý, nội dung, đánh giá và email trả lời (tuỳ chọn), phiên bản app, hệ điều hành, trang hiện tại và mã cài đặt
  ngẫu nhiên tới `pro.anytools.world/v1/feedback`. Máy chủ lưu bản băm của mã cài đặt. Khi đăng nhập, góp ý vẫn
  gắn với tài khoản và giấy phép dù bạn xoá email trả lời. Thông tin chẩn đoán chỉ được gửi khi bạn tích chọn.
- **Ngoài ra không gì cả.** Không thống kê, không báo cáo lỗi tự động. Cài đặt → Trợ giúp & Góp ý → Sao chép thông tin chẩn đoán chỉ
  chép vào bộ nhớ tạm; bạn tự quyết dán ở đâu.

### Điều khoản

- AnyProfile là phần mềm tự do theo giấy phép GNU AGPL v3 trở lên, cung cấp **nguyên trạng, không bảo đảm**
  (mục 15–16 của giấy phép).
- Bạn tự chịu trách nhiệm tuân thủ điều khoản của mọi trang và nền tảng bạn dùng cùng app, và pháp luật nơi bạn
  sống. Nhiều nền tảng giới hạn số tài khoản một người được dùng; AnyProfile không thay đổi các quy định đó.
- Không dùng AnyProfile để lừa đảo, spam, lách lệnh cấm, hay truy cập tài khoản không phải của bạn.
- Máy mobile là Android 12.1 chạy trong máy ảo cục bộ (Hypervisor.framework trên macOS, WHPX trên Windows),
  không phải điện thoại thật, và ứng dụng nhận ra được điều đó. AnyProfile không che giấu việc này, và không hứa tài
  khoản dùng trên đó sẽ không bị hạn chế.
- Hãy sao lưu những gì quan trọng (Cài đặt → Sao lưu). Mất một mục trong Keychain hoặc Credential Manager có thể làm profile bị đăng
  xuất khỏi mọi trang.
