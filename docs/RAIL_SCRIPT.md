# Rail Script

Rail Script, Rail motorunun script dilidir. Rust'a benzer ama daha kolaydır:
borrow checker yok, lifetime yok, tipler isteğe bağlı, `mut` yazılabilir ama
zorunlu değil. Dosyalar `.rail` uzantılıdır ve kaydedince oyun çalışırken
yeniden yüklenir.

```rust
// Node'un üzerinde yaşayan durum (her script örneğine ayrı)
let mut speed: f32 = 2.0;
let mut hits = 0;
const JUMP: f32 = 1.5;

// Node sahneye girince bir kere çalışır
fn ready() {
    println!("{} hazir, hiz = {speed:.1}", name());
}

// Her karede çalışır
fn process(dt: f32) {
    let mut p = pos();
    if action("jump") && p.y < 0.01 {
        p.y += JUMP;
        set_pos(p);
    }
    set_rot_y(rot_y() + speed * dt);
}

fn hasar(miktar: f32) -> f32 {
    hits += 1;
    hits as f32 * miktar        // ';' olmayan son satır geri döner
}
```

## Rust'tan farkları

| Rust | Rail Script |
|---|---|
| `let x: f32 = 1.0;` | aynı; tip yazmasan da olur: `let x = 1.0;` |
| `let mut` zorunlu | `mut` isteğe bağlı |
| `i32`, `f32`, `usize` ayrı | hepsi tek sayı tipi; `as f32` yazılabilir, bir şey yapmaz |
| struct, enum, match, trait | yok (ileride) |
| `Vec`, `String` metodları | metinler `+` ile birleşir: `"skor: " + str(s)` |
| `;` zorunlu | çoğu yerde isteğe bağlı |

## Söz dizimi

- Değişken: `let`, `let mut`, en üstte `const` / `static` da olur
- Fonksiyon: `fn ad(a: f32, b: Vec3) -> f32 { ... }`
- Koşul: `if x > 0.0 { } else if x < 0.0 { } else { }`
- Döngü: `while k { }`, `loop { break; }`, `for i in 0..10 { }`, `for i in 1..=5 { }`
- Operatörler: `+ - * / %`, `== != < <= > >=`, `&& || !`, `+= -= *= /=`
- Vec3: `Vec3::new(1.0, 2.0, 3.0)`, `v.x`, `v.y += 1.0`, `Vec3::ZERO`, `Vec3::ONE`, `Vec3::X/Y/Z`
- Yazdırma: `println!("x = {}", x)`, `println!("{x}")`, `println!("{:.2}", y)`, `format!(...)`
- Sabitler: `PI`, `TAU`

## Hazır fonksiyonlar

Fonksiyon olarak ya da metod olarak çağrılabilir (`sin(x)` = `x.sin()`).

`vec3 / Vec3::new`, `len / length`, `normalize`, `dot`, `sin`, `cos`, `tan`,
`atan2`, `sqrt`, `abs`, `min`, `max`, `floor`, `ceil`, `round`, `clamp`,
`lerp`, `str / to_string`, `print`

## Node fonksiyonları

| Fonksiyon | Ne yapar |
|---|---|
| `pos()` / `set_pos(v)` | yerel konum |
| `global_pos()` | dünya konumu |
| `rot_y()` / `set_rot_y(a)` | Y ekseninde dönüş (radyan) |
| `scale()` / `set_scale(v)` | ölçek |
| `visible()` / `set_visible(b)` | görünürlük |
| `time()` | oyun başından beri geçen süre |
| `action("jump")` | tuş eylemi basılı mı |
| `emit("sinyal")` | sinyal gönderir |
| `name()` | node'un adı |

## Kancalar

- `fn ready()`: node sahneye girince bir kere
- `fn process(dt)`: her karede
- `fn on_signal(ad)`: bir sinyal gelince

## Güvenlik

Scriptler belleğe, dosyalara ya da ağa dokunamaz. Sonsuz döngü ya da sonsuz
özyineleme oyunu dondurmaz; hata konsola yazılır.

## Daha fazlası lazımsa

Ağır ya da karmaşık oyun mantığını gerçek Rust ile yaz: `NodeScript`
trait'ini uygula, bir isimle kaydet ve sahnede `Script(plugin: "Ad")` ile
bağla. Bu kod tam hızda çalışır ama değiştirince yeniden derlemek gerekir.
