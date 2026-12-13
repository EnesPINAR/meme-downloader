# Meme Downloader

Telegram botu veya manuel arayüz üzerinden YouTube ve YouTube Shorts videolarını (isteğe bağlı başlangıç–bitiş aralığıyla) indiren sade Rust masaüstü uygulaması.

## Özellikler

- **Telegram Bot Entegrasyonu:** Telefondan YouTube → *Paylaş → Telegram* ile botunuza gönderdiğiniz linkleri otomatik olarak algılar, indirir ve videoyu doğrudan Telegram sohbetine geri gönderir (50 MB sınırına kadar; isteğe bağlı olarak gönderim sonrası bilgisayardan otomatik silme destekli).
- **Manuel İndirme:** Uygulama arayüzünden doğrudan link ve başlangıç/bitiş süresi girerek indirme yapabilirsiniz.
- **YouTube & Shorts Desteği:** Normal YouTube linkleri (`youtu.be/...`, `youtube.com/watch?v=...`) ve Shorts linkleri (`youtube.com/shorts/...`) ile çalışır.
- **40 Saniye Kuralı & Parametre Doğrulama:**
  - Zaman aralığı verilmemişse ve video **≤ 40 sn** ise tamamı indirilir; **> 40 sn** ise indirme iptal edilir.
  - Zaman aralığı verilmişse (ör. `(12.30 - 13.00)` veya `12:30 - 13:00`): aralık **≤ 40 sn** ise yalnızca o aralık indirilir; **> 40 sn** ise indirme iptal edilir.
  - Hatalı parametre girilmişse: video **> 40 sn** ise indirme iptal edilir; **≤ 40 sn** ise kullanıcı uyarılır ve videonun tamamı indirilir.

## Kurulum ve Çalıştırma

Uygulamanın çalışması için sisteminizde `yt-dlp` ve `ffmpeg` kurulu olmalıdır.

```powershell
cargo run --release
```

## Telegram Botu Nasıl Kurulur?

1. Telegram'da **@BotFather** ile sohbet başlatın ve `/newbot` komutunu gönderin.
2. Botunuza bir isim ve kullanıcı adı verdikten sonra size verilen **Bot Token**'ı kopyalayın.
3. Uygulamadaki **Telegram Botu Ayarları** bölümüne token'ı yapıştırıp **Botu Başlat**'a tıklayın.
4. Güvenlik için botunuza bir mesaj attıktan sonra ekranda görünen **Son algılanan ID** değerinin yanındaki **Kullan** butonuna basarak yalnızca kendi sohbetinize izin verebilirsiniz.

## Desteklenen Mesaj Formatları

```text
https://youtu.be/9SdTc-8PxRQ?si=Y1glVOrGqLNdJe0U
https://youtu.be/3ctVMC-4dvU?si=m45l2kcOdP0HTmqY (12.30 - 13.00)
https://www.youtube.com/shorts/abc123XYZ
https://youtu.be/VIDEO_ID 0:15 - 0:40
```
