/*
 * Turkish copy for the RBS product site.
 * Written directly in natural, idiomatic Turkish (not translated word-for-word from English).
 * Default repository markup remains English per ADR-0011.
 */

window.RBS_I18N = {
  tr: {
    "meta.title": "RBS · Eklenti Yığınına Dönüşmeyen Yayın ve Kayıt Stüdyosu",
    "meta.description": "Rust ile sıfırdan geliştirilen açık kaynaklı yayın ve kayıt stüdyosu. Yatay + dikey aynı anda yayın, dahili ses mikseri ve LUFS ölçer, ayrı kanal kayıt ve OBS sahne aktarma.",

    "nav.why": "Neden RBS?",
    "nav.builtin": "Dahili Özellikler",
    "nav.sd": "Stream Deck",
    "nav.migrate": "OBS'ten Geçiş",
    "nav.roadmap": "Yol Haritası",
    "nav.download": "İndir",

    "hero.eyebrow": "Rust Broadcasting Software · Erken Erişim",
    "hero.title": "Eklenti yığınına dönüşmeyen yayın stüdyosu.",
    "hero.lead": "OBS kullanıyorsanız RBS'e yabancılık çekmezsiniz. Dikey yayın ekranı, yayıncı ses mikseri, kaynakları ayrı kaydetme ve kamera arka planı silme gibi sonradan eklentiyle kurduğunuz ne varsa içinde hazır gelir. Üstelik Rust ile sıfırdan yazıldığı için bilgisayarınızı yormaz.",

    "cta.mac": "macOS için İndir",
    "cta.win": "Windows için İndir",
    "cta.unsignedBtn": "İmzasız erken sürüm — nasıl açılır?",
    "cta.free": "Ücretsiz ve açık kaynak (GPL-3.0)",
    "cta.source": "Kaynak koddan derle",
    "cta.unsignedIntro": "Erken erişim sürümleri henüz dijital imzalı değildir. Canlı yayına çıkmadan önce kendi ortamınızda test etmenizi öneririz.",
    "cta.unsignedMac": "macOS 14 ve öncesinde RBS.app'e sağ tıklayıp Aç deyin. macOS 15 ve sonrasında uygulamayı bir kez açmayı deneyin, ardından Sistem Ayarları › Gizlilik ve Güvenlik'te Yine de Aç'a basın. Ya da Terminal'de tek seferlik şu komutu çalıştırın:",
    "cta.unsignedWin": "SmartScreen uyarısında Ek bilgi'ye tıklayıp Yine de çalıştır'ı seçin.",

    "tab.0": "Yatay + Dikey Yayın",
    "tab.1": "Stüdyo Modu",
    "tab.2": "Hızlı Komutlar (⌘K)",
    "tab.3": "Ses Mikseri ve LUFS",
    "tab.4": "Güvenli AI Kontrolü",

    "tab.caption.0": "<strong>Aynı anda hem 16:9 hem 9:16:</strong> Kameranızı ve ekran kaydınızı bilgisayara iki kez yakalatmadan hem YouTube/Twitch hem de Shorts/TikTok için aynı anda kadrajlayın.",
    "tab.caption.1": "<strong>Yayına vermeden önce kontrol edin:</strong> Stüdyo Modu'nda alt bant yazılarını ve sahne değişikliklerini sol ekranda hazırlayıp tek tuşla canlı yayına aktarın.",
    "tab.caption.2": "<strong>Menülerde kaybolmayın (⌘K):</strong> Kayıt başlatma, yayına geçme, kurgu için işaret bırakma (M) ve tüm ayarlara klavyeden anında ulaşın.",
    "tab.caption.3": "<strong>Ekstra ses eklentisine gerek yok:</strong> Mikserin içinde hazır gelen EBU R128 ses yüksekliği ölçer ile yayında -14 LUFS seviyesini kolayca tutturun.",
    "tab.caption.4": "<strong>Canlı yayını riske atmayan yapay zeka:</strong> Claude veya Cursor sahne hazırlamanıza yardım eder; ancak yayındayken sahneyi değiştirecek veya kaydı kesecek komutlar otomatik engellenir.",

    "why.eyebrow": "Neden OBS'ten Geçmelisiniz?",
    "why.title": "Eski bir altyapıyı yamamak yerine sıfırdan tasarlandı.",
    "why.lead": "OBS yıllardır işini harika yapıyor; ancak 15-20 sahnelik büyük kurulumlarda arkada biriken yük, uzun yayınlarda ses kayması ve geri alınamayan hatalar ancak çekirdekten çözülebilir.",

    "why.sleep.title": "Ekranda görünmeyen kaynak işlemci harcamaz.",
    "why.sleep.body": "OBS'te diğer sahnelerde açık unuttuğunuz tarayıcı panelleri ve videolar arka planda sistem kaynağını tüketmeye devam eder. RBS ise yayında olmayan kaynakları tamamen uykuya alır; o sahneye geçtiğiniz anda ~100 milisaniyede uyandırır.",
    "why.m1": "Gizli sahnelerin sistem yükü",
    "why.m2": "Sahneye geçerken uyanma süresi",

    "sim.prompt": "Sahneler arası geçişi deneyin:",
    "sim.s1": "Sohbet Sahnesi",
    "sim.s2": "Kodlama + Kamera",
    "sim.s3": "Mola Ekranı",
    "sim.bar.all": "Tüm sahneler hep açık kalsaydı",
    "sim.bar.rbs": "RBS'te şu an gerçekten çalışan",

    "why.c1.kicker": "Her İşlemde Geri Alma",
    "why.c1.title": "Kamerayı yanlışlıkla mı kaydırdınız? ⌘Z yapın.",
    "why.c1.body": "Sahnedeki konum değişiklikleri, kırpmalar ve filtre ayarları tek bir geçmişte tutulur. Eliniz çarptığında anında geri alabilirsiniz. Ayrıca bir bileşen hata verirse yayın kesilmez, sorunlu parça atlanıp devam edilir.",

    "why.c2.kicker": "Tek Saat, Sıfır Ses Kayması",
    "why.c2.title": "Saatler süren yayınlarda ses ve görüntü birbirinden kopmaz.",
    "why.c2.body": "Kameralar, mikrofonlar ve kayıt çıktıları kayma telafili tek bir merkez saate göre senkronize edilir. macOS'ta görüntü işlemciden geçmeden doğrudan GPU üzerinden donanım kodlayıcıya iletilir.",

    "builtin.eyebrow": "Kutudan Çıktığı Gibi",
    "builtin.title": "Her güncellemede bozulan eklentilerin peşinde koşmayın.",
    "builtin.lead": "Çoğu yayıncının OBS'i kurduktan sonra forumlardan tek tek indirip bir araya getirdiği sekiz temel araç RBS'in içinde yerleşik olarak gelir.",

    "tbl.col1": "İhtiyaç",
    "tbl.col2": "OBS'te Nasıl Yapılıyor?",
    "tbl.col3": "RBS'te Nasıl?",

    "r1.name": "Yatay + Dikey Aynı Anda Yayın",
    "r1.obsTag": "Aitum Vertical eklentisi gerekir",
    "r1.obs": "Ayrı panel kurulumu ister; büyük OBS güncellemelerinde sık sık uyumsuzluk yaşar.",
    "r1.rbsTag": "İçinde hazır gelir",
    "r1.rbs": "İkinci 9:16 dikey ekran aynı kamera ve ekran kaynağını ek yük bindirmeden kullanır; yayını tek tuşla birlikte başlatır.",

    "r2.name": "Yayıncı Ses İşleme ve LUFS",
    "r2.obsTag": "Harici VST paketleri + ek paneller",
    "r2.obs": "Standart olarak yalnızca basit ses çubuğu vardır; ses yüksekliği (LUFS) hedefi ve otomatik müzik kısma için eklenti aranır.",
    "r2.rbsTag": "İçinde hazır gelir",
    "r2.rbs": "Gürültü engelleme (Gate), konuşunca müziği kısma (Ducker), Kompresör, EQ, Limiter ve canlı -14 LUFS ölçer mikserde hazırdır.",

    "r3.name": "Kaynakları Ayrı Kaydetme (ISO)",
    "r3.obsTag": "Source Record eklentisi",
    "r3.obs": "Aynı anda birden fazla kayıt açıldığında en sık çökme yaratan eklentilerden biridir; kurguda dosyaları elle eşleştirirsiniz.",
    "r3.rbsTag": "İçinde hazır gelir",
    "r3.rbs": "İstediğiniz kaynakta 'Ayrı kaydet'i açmanız yeterli. Yayındayken M tuşuyla önemli anları işaretleyip kurguya (Final Cut / DaVinci) hazır zaman çizelgesi aktarabilirsiniz.",

    "r4.name": "Yeşil Perdesiz Arka Plan Silme",
    "r4.obsTag": "Üçüncü parti arka plan eklentisi",
    "r4.obs": "Elle kurulum gerektirir ve işlemciye ciddi yük bindirebilir.",
    "r4.rbsTag": "İçinde hazır gelir",
    "r4.rbs": "macOS'ta Apple Vision, Windows'ta DirectML donanım hızlandırmasıyla arka planı şeffaf yapabilir, bulanıklaştırabilir veya düz renk verebilirsiniz.",

    "r5.name": "Fare Yaklaştırma ve Tıklama Vurgusu",
    "r5.obsTag": "Harici uygulamalar veya Lua betikleri",
    "r5.obs": "Yüksek çözünürlüklü ve çoklu monitörlerde imleç konumu sık sık şaşar veya takılarak çalışır.",
    "r5.rbsTag": "İçinde hazır gelir",
    "r5.rbs": "Eğitim ve yazılım yayınları için fareyi pürüzsüz takip eden yakınlaştırma (zoom), tıklama halkaları ve spot vurgusu doğrudan GPU'da çalışır.",

    "r6.name": "Sahneler Arası Akıcı Kayma",
    "r6.obsTag": "Move Transition eklentisi",
    "r6.obs": "Tam ekran kameranın köşedeki küçük pencereye kayarak küçülmesi için ayrı geçiş filtreleri kurmak gerekir.",
    "r6.rbsTag": "İçinde hazır gelir",
    "r6.rbs": "İki sahnede ortak olan kamera veya ekran kaynağı, sahne değiştiğinde kesilmek yerine yeni konumuna ve boyutuna akıcı biçimde kayarak yerleşir.",

    "r7.name": "macOS Tam Uygulama Yakalama",
    "r7.obsTag": "Tek pencere yakalama",
    "r7.obs": "Tüm ekranınızı paylaşmadığınız sürece uygulamanın üst menüleri, sağ tık kutuları ve alt pencereleri yayında görünmez.",
    "r7.rbsTag": "macOS'ta yerleşik",
    "r7.rbs": "Seçtiğiniz uygulamanın tüm pencerelerini, açılır menülerini ve diyalog kutularını tek bir temiz kaynak olarak yakalar.",

    "r8.name": "Otomatik Sahne Kuralları",
    "r8.obsTag": "Advanced Scene Switcher",
    "r8.obs": "Yeteneklidir ancak ana ekrandan kopuk, devasa bir ayar penceresinin içinde kaybolursunuz.",
    "r8.rbsTag": "İçinde hazır gelir",
    "r8.rbs": "Öne gelen uygulamaya, mikrofon sesine veya saate göre otomatik sahne değiştiren sade kurallar paneli ve tek tıkla duraklatma düğmesi sunar.",

    "mig.eyebrow": "İki Dakikada Geçiş",
    "mig.title": "Yıllardır kurduğunuz OBS sahnelerini sıfırdan hazırlamayın.",
    "mig.body": "Mevcut sahne düzeninizi çöpe atmanıza gerek yok. RBS'in içindeki aktarma sihirbazı OBS sahne koleksiyonlarınızı, kaynak boyutlarınızı, ses filtrelerinizi ve kısayollarınızı saniyeler içinde içeri alır; üstelik bilgisayarınızdaki OBS dosyalarına hiç dokunmaz.",
    "mig.li1": "Sahneleri, kamera/ekran yerleşimlerini, kırpmaları ve ses filtrelerini otomatik taşır.",
    "mig.li2": "Alıştığınız klavye kısayollarını RBS karşılıklarıyla eşleştirir.",
    "mig.li3": "Birebir karşılığı olmayan özel eklentileri gizlemek yerine açıkça raporlar.",

    "mig.term.head": "OBS Aktarma Sihirbazı",
    "mig.term.sub": "Uygulama İçi ve Komut Satırı",
    "mig.term.l1": "OBS profili ve sahne koleksiyonu okunuyor...",
    "mig.term.l2": "✓ 14 sahne, 31 kaynak ve 19 yerleşim aktarıldı",
    "mig.term.l3": "✓ Ses filtreleri eşleştirildi: Gürültü Engelleme, Kompresör, Ducker",
    "mig.term.l4": "✓ 22 klavye kısayolu tanımlandı",
    "mig.term.l5": "! 1 harici özel efekt raporda belirtildi",
    "mig.term.l6": "Tamamlandı. Orijinal OBS dosyalarınızda hiçbir değişiklik yapılmadı.",

    "sd.eyebrow": "Elgato Stream Deck Desteği",
    "sd.title": "Yayın durumunu doğrudan tuşların üzerinde canlı görün.",
    "sd.lead": "Sahne geçişleri, kayıt sayacı, mikrofon susturma, kamera arka plan kesme filtresi, kurgu işaretçisi ve ses kadranları RBS ile çift yönlü çalışır. Uygulamada neyi değiştirirseniz tuş üzerindeki ekran da anında güncellenir.",
    "sd.now.head": "Şu an eklenti dosyasıyla kurulabiliyor",
    "sd.now.body": "Erken erişim süresince sürüm paketinden çıkan",
    "sd.now.body2": "dosyasına çift tıklayarak saniyeler içinde Stream Deck 7.1+ uygulamanıza ekleyebilirsiniz.",
    "sd.soon.head": "Yakında Elgato Marketplace'te",
    "sd.soon.body": "İmzalı masaüstü sürümleriyle birlikte çok yakında doğrudan Elgato Marketplace üzerinden tek tıkla kurulup otomatik güncellenebilecek.",
    "sd.connected": "Bağlı · 4456",
    "sd.hint": "Canlı durum geri bildirimini denemek için yukarıdaki tuşlara veya ses kadranlarına tıklayın",

    "ctrl.mcp.kicker": "Güvenlik Sınırlı Yapay Zeka (MCP)",
    "ctrl.mcp.title": "Claude veya Cursor sahne kursun, ama canlı yayına dokunamasın.",
    "ctrl.mcp.body": "Dahili MCP sunucusunu açarak yapay zeka araçlarına sahne hazırlatabilir veya ses ayarı yaptırabilirsiniz. Yayındaki görüntüyü değiştirecek ya da kaydı durduracak komutlar siz izin vermediğiniz sürece otomatik olarak geri çevrilir.",
    "ctrl.log1": "Claude üzerinden uygulandı · ⌘Z ile geri alınabilir",
    "ctrl.ok": "✓ Uygulandı",
    "ctrl.log2": "Canlı yayında olduğunuz için otomatik engellendi",
    "ctrl.blocked": "✕ Engellendi",

    "road.eyebrow": "Şeffaf Durum Özeti",
    "road.title": "Bugün neler hazır, 1.0 sürümüne giderken sırada ne var?",
    "road.lead": "RBS şu an açık Erken Erişim aşamasında. Şişirilmiş vaatler yerine bugün neleri hemen kullanabileceğinizi ve üzerinde çalıştığımız başlıkları açıkça paylaşıyoruz.",

    "road.now.title": "Bugün İndirip Kullanabilecekleriniz",
    "road.now.badge": "Erken Erişimde Hazır",
    "road.r1.t": "macOS ve Windows Masaüstü Uygulaması",
    "road.r1.d": "Donanım hızlandırmalı GPU birleştirme ve kayıt (VideoToolbox, NVENC, AMF), Stüdyo Modu, koyu ve açık tema desteği.",
    "road.r2.t": "Çift Ekran Yayın ve Uyuyan Kaynaklar",
    "road.r2.d": "Aynı anda 16:9 + 9:16 kadrajlama ve arkada kalan sahneler için %0 işlemci tüketen uyku modu.",
    "road.r3.t": "Dahili Ses Mikseri, Arka Plan Silme ve İmleç Yaklaştırma",
    "road.r3.d": "Tam ses işleme zinciri, -14 LUFS ölçer, yeşil perdesiz kamera kesme, fare yakınlaştırma, NDI girişi ve OBS sahne aktarıcı.",
    "road.r4.t": "Akıllı Hizalama, Önizleme Yakınlaştırma ve Aranabilir Özellikler",
    "road.r4.d": "Kaynaklar birbirinin kenarına, ortasına ve boyutuna oturur, seçim çerçevesi döndürmeyi takip eder, önizleme piksel düzeyine kadar yakınlaşır ve Özellikler panelinde yazdıkça istediğiniz ayarı bulursunuz.",
    "road.r5.t": "Ses Kontrolü ve Anlaşılır Sorun Uyarıları",
    "road.r5.d": "Mikrofonunuzdan alınan kısa bir deneme kaydı, kendi sesinizde işe yaradığı görülen filtreleri önerir. Kare kaybı, dolan disk ya da kopan bağlantı, sebebiyle birlikte doğrudan Program panelinde yazar.",
    "road.r6.t": "Geçiş Animasyonu ve Hazır Örnek Sahneler",
    "road.r6.d": "Hareketli diyafram geçişi de dahil olmak üzere hazır örnek sahneler ve çıkış profilleriyle başlayın, sonra kendinize göre düzenleyin.",

    "road.next.title": "1.0 Öncesi Sırada Olanlar",
    "road.next.badge": "Geliştiriliyor",
    "road.n1.t": "Sunucusuz Uzak Konuk Bağlantısı (WebRTC)",
    "road.n1.d": "Arada üçüncü parti bir bulut sunucusu olmadan, yankı engellemeli doğrudan bağlantı ile yayına uzaktan konuk alma.",
    "road.n2.t": "Çökmeyen WebAssembly Eklenti Sistemi",
    "road.n2.d": "Güncellemelerde bozulmayan ve kendi korumalı alanında çalıştığı için hata verse bile yayını çökertmeyen yeni nesil eklenti altyapısı.",
    "road.n3.t": "İmzalı Kurulum Paketleri ve Tam Linux Desteği",
    "road.n3.d": "Onaylı macOS / Windows kurulum sihirbazları, görsel 6 kanallı ses yönlendirme ekranı ve eksiksiz Linux masaüstü uyumu.",

    "bot.title": "Mevcut OBS düzeninizi bozmadan RBS'i yan yana deneyin.",
    "bot.body": "Sahnelerinizi içeri aktarmak OBS ayarlarınıza dokunmaz. Erken erişim sürümünü indirip kendi sahnelerinizle test edin, görüşlerinizi bizimle paylaşın.",
    "bot.dl": "Erken Erişim Sürümünü İndir",
    "bot.gh": "GitHub'da İncele",

    "foot.copy": "RBS · Ücretsiz ve açık kaynaklı yazılım (GPL-3.0) · © 2026 Salih Cantekin ve katkıda bulunanlar",
    "foot.releases": "Sürümler",
    "foot.status": "Ayrıntılı Durum Tablosu",
    "foot.adr": "Mimari Kararlar (220+ ADR)",
    "foot.issues": "Geri Bildirim ve Hata Bildirimi"
  }
};
