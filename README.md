<div align="center">

<img src="assets/logo_icon.png" alt="SözAkışı Logo" width="112" />

# **Söz**Akışı

**YouTube Music ve tarayıcılar için ultra hafif, arka plansız, 144 Hz GPU hızlandırmalı masaüstü şarkı sözleri.**

*Rust + DirectComposition + Direct2D + DirectWrite*

[![Tek Tıkla İndir](https://img.shields.io/badge/İndir-SozAkisi.exe%20(Windows%20x64)-FF3B47?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/MuhammedCCeylan/SozAkisi/releases/latest/download/SozAkisi.exe)
[![ZIP Paketi](https://img.shields.io/badge/ZIP-SozAkisi--v2.1.3--win--x64.zip-19191F?style=for-the-badge&logo=github&logoColor=white)](https://github.com/MuhammedCCeylan/SozAkisi/releases/latest/download/SozAkisi-v2.1.3-win-x64.zip)
[![Sürüm](https://img.shields.io/github/v/release/MuhammedCCeylan/SozAkisi?style=for-the-badge&color=34D399)](https://github.com/MuhammedCCeylan/SozAkisi/releases/latest)
[![Lisans](https://img.shields.io/badge/Lisans-MIT-2D2D34?style=for-the-badge)](LICENSE)

<br/>

<img src="docs/studio.png" alt="SözAkışı Stüdyo Arayüzü" width="760" />

</div>

---

## Tek Tıkla Kurulum (Kurulum Gerektirmez)

1. Yukarıdaki **[SozAkisi.exe](https://github.com/MuhammedCCeylan/SozAkisi/releases/latest/download/SozAkisi.exe)** düğmesine tıkla ve indir *(~8.8 MB, tek dosya — .NET, Python veya ek kurulum gerekmez)*.
2. `SozAkisi.exe`'yi çalıştır. *(Windows SmartScreen uyarı verirse: **Ek bilgi → Yine de çalıştır**).*
3. YouTube Music Masaüstü Uygulaması veya Chrome/Edge/Brave üzerinden herhangi bir şarkı aç — sözler otomatik olarak ekranının alt kenarından yukarı çıkar!

> Düzenlenebilir hazır JSON animasyon preset'leri ve `fonts/` klasörüyle birlikte indirmek istersen [SozAkisi-v2.1.3-win-x64.zip](https://github.com/MuhammedCCeylan/SozAkisi/releases/latest/download/SozAkisi-v2.1.3-win-x64.zip) paketini seçebilirsin.

---

## Özellikler

- **Arka plansız, saf beyaz vektör yazı:** İnce koyu konturlu, sinema altyazısı netliğinde; hem koyu hem açık uygulamaların üstünde okunabilir. İstersen Stüdyo'dan `Cam kapsül` moduna da geçebilirsin.
- **Tüm uygulamaların en üstünde & tıklama geçişli:** `HWND_TOPMOST` + `WS_EX_TRANSPARENT` sayesinde çalışırken tıklamaların doğrudan arkadaki uygulamaya gider. `Discord / Zoom` ekran paylaşımında gizleme (`WDA_EXCLUDEFROMCAPTURE`) desteklidir.
- **10 hazır + özel JSON animasyon motoru:**
  - `Yörünge Çemberi (Sağ→Sol)` — harfler alt kenardaki görünmez dev çember üzerinde sağdan sola eğimli dönüp ekranın altına iner.
  - `Geniş Ufuk Çemberi`, `Alttan Fırlama`, `3B Plak Silindiri`, `Sinema Dolgu Akışı`, `Kelime Kelime Zıplama`, `İpek Şerit Akışı`, `Merkez Yelpaze`, `Daktilo Belirme`, `Ritim Tepkili Fırlama` (`WASAPI`).
  - `assets/animations/` veya `%LOCALAPPDATA%\SozAkisiV2\animations\` klasörüne kendi `.json` dosyanı bırakarak yeniden başlatmadan yeni animasyon ekleyebilirsin.
- **Özel yazı tipi sürükle-bırak:** Herhangi bir `.ttf`, `.otf` veya `.ttc` dosyasını Stüdyo penceresine sürükleyip bırak — DirectWrite ile anında aktif olur.
- **6 katmanlı dayanıklı söz motoru:**
  - **SQLite** kalıcı önbellek
  - Paralel arama: **LRCLIB** + **NetEase Cloud Music** (`.lrc` / kelime bazlı `.yrc` / çeviri) + **KuGou HTTPS** (`.krc`)
  - **YouTube TimedText** (`videoId` varsa) + akıllı başlık temizleme (`Official Video`, `feat.`, `- Topic`, `netd müzik`)
  - **`Slowed + Reverb` / `Sped Up` otomatik süre ölçekleme**
  - **Lyrics.ovh** yedek (Türkçe karakter bozulma filtresiyle)
  - `.lrc`, `.srt`, `.vtt` ve `.txt` dosyalarını sürükle-bırakla içe aktarma
- **Hafif native performans & akıllı GPU tasarrufu:** ~60–75 MB RAM (`--tray`), adaptif FPS limiti (geçişlerde varsayılan `60 FPS`, yumuşak akışta `30 FPS`, sabit/boşta `0 FPS`), gizli Stüdyo'da uyku modu, ve WASAPI ses analizini yalnızca `Ritim Tepkili Fırlama` veya `Çıldırma` modu açıkken çalıştırma.

---

## Global Kısayollar

| Kısayol | İşlev |
| :--- | :--- |
| `Ctrl + Alt + L` | Söz katmanını gizle / göster |
| `Ctrl + Alt + H` | **Çıldırma / drop modunu** aç / kapat (sese ve vurgulara tepkili) |
| `Ctrl + Alt + →` / `←` | Sonraki / önceki animasyon preset'i |
| `Ctrl + Alt + ↑` / `↓` | Zaman kaymasını `±0.1 sn` ayarla |
| `Ctrl + Alt + K` | Konum kilidini aç / kapat (sürükle) |

Sistem tepsisindeki (sağ alt) kırmızı **SözAkışı** simgesine çift tıklayarak **Stüdyo** penceresini istediğin zaman açabilirsin. Stüdyo'yu kapattığında bellekten düşer, sözler arka planda akmaya devam eder.

---

## Kaynaktan Derleme

Gereksinimler: Windows 10/11 (x64), Rust toolchain (`x86_64-pc-windows-msvc`), MSVC C++ Build Tools & Windows SDK.

```powershell
git clone https://github.com/MuhammedCCeylan/SozAkisi.git
cd SozAkisi
cargo test --workspace
cargo build --release --bin sozakisi
```

Çıktı dosyası: `target\release\sozakisi.exe` (çalıştırmadan önce `assets/` klasörünü `.exe` yanına kopyalamanız yeterlidir; gömülü varsayılan preset'ler yine de `assets/` olmadan çalışır).

## Lisans

[MIT](LICENSE) — Muhammed Can Ceylan
