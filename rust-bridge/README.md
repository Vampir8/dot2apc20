# dot2 MIDI

Natywna aplikacja dla Windows w Rust i GPUI. Wykrywa Akai APC40 pierwszej generacji i Akai APC20 podłączone przez USB, także kilka egzemplarzy tego samego modelu. Ruch do dot2 przechodzi przez jedną sesję Web Remote.

## Uruchomienie

1. W dot2 lub dot2 onPC włącz **Web Remote** w **Setup → Global Settings**. [Instrukcja MA Lighting](https://help.malighting.com/dot2/en/help/key_ht_use_web_remote.html)
2. Podłącz APC40, APC20 lub oba urządzenia. Zamknij poprzedni skrypt i inne aplikacje blokujące ich porty MIDI.
3. Uruchom **dot2-midi.exe**. Aplikacja czeka na lokalny dot2 onPC pod adresem **ws://127.0.0.1:80/** i loguje się z domyślnym hasłem **remote**.
4. Dla osobnej konsoli lub innego hasła kliknij **Zatrzymaj** albo **Rozłącz**, wpisz dane Web Remote i kliknij **Połącz**.

## Podgląd kontrolerów

Ciemny widok pokazuje karty podłączonych egzemplarzy. **Wszystkie** układa karty obok siebie, a wybranie urządzenia otwiera jego panel i filtruje dziennik. Trzymany przycisk rozświetla się od razu, a po puszczeniu podświetlenie zostaje na ułamek sekundy. Mierniki pokazują ostatnią pozycję suwaków, a **Cue Level** pokazuje ostatnią zmianę pokrętła ze znakiem, np. **+1** lub **−1**. Podgląd działa również przy rozłączonym Web Remote.

Przycisk **Zdarzenia** otwiera chowany dziennik, który pokazuje wejście MIDI, wysłane polecenia, odpowiedzi dot2 i zaobserwowane zmiany stanu.

APC40 domyślnie zajmuje Wing 1, a APC20 Wing 2. Kolejne egzemplarze startują z ustawieniem **Bez wyjścia**. Przycisk **Przełącz Wing** na karcie urządzenia przekazuje sterowanie temu egzemplarzowi i zwalnia przyciski trzymane przez poprzednie urządzenie.

Interfejs używa Inal Sans z Rustyfiles. Pliki fontów, informacja o autorstwie i licencja OFL są w katalogu assets/fonts.

## Sterowanie

| Kontroler | Wing | Funkcja suwaka Master | Przycisk nuty 80 |
| --- | --- | --- | --- |
| APC40 pierwszej generacji | 1 | Grand Master | Strona 18 |
| APC20 | 2 | Pierwszy executor na bieżącej stronie | Strona 17 |

APC40: **Track Select** wybiera strony 9–16, **Master** wybiera stronę 18, a przyciski MIDI 62–65 wybierają strony 19–22. **Shift** działa podczas przytrzymania również przy samym APC40. **Shift + A/B/C/D** w pierwszym rzędzie Device Control wybiera odpowiednio **Move**, **Copy**, **Delete** albo **Edit**. Pad wybiera executor na dowolnym z dwóch kontrolerów. Move i Copy wymagają wskazania źródła i celu. Stop anuluje tryb i wysyła `Clear`, a Play anuluje aktywny tryb poleceń.

**Cue Level** APC40 steruje PAN. Strzałki zmieniają PAN i TILT z krokiem ustawianym przez Nudge. Enkodery CC 16–23 przyjmują przypisania aktywnego presetu dot2, a przyciski MIDI 91 i 93 przełączają bank atrybutów. Pokrętła CC 52–55 sterują suwakami executorów 5–2 i pokazują ich wartości na pierścieniach LED. **Scene Launch** i **Stop All Clips** sterują executorami na stronie 17.

APC20: **Track Select** wybiera strony 1–8, **Note Mode** wybiera stronę 17, a **Scene Launch** i **Shift** uruchamiają executory na stronie 17. **Cue Level** steruje TILT. Diody Solo/Cue świecą, gdy odpowiadające im executory są uruchomione. Przy obu kontrolerach wybór bieżącej strony jest wspólny.

Matryca stosuje kolory z trybu 2 skryptu dot2apc60.js. Rzędy 1–2 są czerwone, 3–4 pomarańczowe, a 5 oraz Clip Stop zielone. Pusty executor jest zgaszony, zaprogramowany zatrzymany świeci stale, a uruchomiony miga. W oknie obrys nadal pozwala zobaczyć fizyczne naciśnięcie.

## API dla programu w Rust

Po uruchomieniu `dot2-midi.exe` otwórz WebSocket pod `ws://127.0.0.1:8765/v1`. Karta **API** obok urządzeń MIDI pokazuje liczbę klientów, połączenia i rozłączenia oraz ostatnie 120 zdarzeń. API jest dostępne dla lokalnych programów na tym samym komputerze. Używa wspólnej sesji Web Remote i przyjmuje do ośmiu jednoczesnych połączeń.

Wysyłaj po jednym obiekcie JSON w każdej tekstowej wiadomości WebSocket. W ciągu trzech sekund od połączenia wyślij `hello` z nazwą programu (maksymalnie 80 bajtów UTF-8) i zaczekaj na `{"type":"ready","version":1}`.

```jsonl
{"type":"hello","name":"Mój program Rust"}
{"type":"on","id":1,"page":2,"executor":101}
{"type":"off","id":2,"page":2,"executor":101}
{"type":"fader","id":3,"page":2,"executor":5,"level":45.25}
{"type":"speed_master","id":4,"master":2,"bpm":128.5}
{"type":"link","id":5}
{"type":"goto_cue","id":6,"page":2,"executor":101,"cue":3.25}
```

`page` i `executor` to numery widoczne w dot2, liczone od 1. `level` to procent od 0 do 100 z dokładnością do dwóch miejsc po przecinku. `id` jest liczbą całkowitą bez znaku i wraca w odpowiedzi. Każde polecenie ma jedną odpowiedź.

`speed_master` ustawia `bpm` w zakresie 0,1–225 dla `master` od 1 do 4. Mostek przekazuje `SpecialMaster 3.N At BPM` przez Web Remote. `link` odpowiada `{"type":"link","id":5,"generation":1}`. `generation` zwiększa się przy nowej sesji dot2 i ma wartość `null` podczas rozłączenia. [Numeracja Speed Masterów w dot2](https://forum.malighting.com/forum/thread/1091-dot2-tipps-und-tricks-nr-34-wie-pausiert-man-effekte/?postID=3987).

`goto_cue` wywołuje wskazany cue na executorze z jego zapisanymi czasami. `cue` jest liczbą z maksymalnie trzema miejscami po przecinku. [Polecenie Goto w dot2](https://help.malighting.com/dot2/en/help/key_keyword_goto.html).

- `{"type":"result","id":3,"status":"sent"}` oznacza zapisanie polecenia do WebSocket dot2. Do stwierdzenia stanu executora potrzebna jest odpowiedź lub odczyt stanu z dot2.
- `{"type":"error","id":3,"code":"dot2_offline"}` oznacza brak sesji dot2. Polecenia odrzucone w trakcie rozłączenia nie są odtwarzane po ponownym połączeniu.
- Pozostałe kody obejmują `dot2_send_failed`, `invalid_hello`, `invalid_json`, `text_required`, `invalid_id`, `invalid_page`, `invalid_executor`, `invalid_level`, `invalid_speed_master`, `invalid_bpm`, `invalid_cue`, `unknown_command` i `bridge_closed`. Odpowiedź na wiadomość bez poprawnego identyfikatora ma `id: null`, a odrzucone `hello` nie zawiera `id`.

Minimalny klient w Rust z zależnościami `tungstenite = "0.29"` i `serde_json = "1"`:

```rust
use serde_json::{Value, json};
use tungstenite::{Message, connect};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut socket, _) = connect("ws://127.0.0.1:8765/v1")?;
    socket.send(Message::Text(json!({"type":"hello", "name":"Sterownik Rust"}).to_string().into()))?;
    let ready: Value = serde_json::from_str(socket.read()?.to_text()?)?;
    if ready["type"] != "ready" || ready["version"] != 1 {
        return Err(format!("API odrzuciło połączenie: {ready}").into());
    }
    let command = json!({"type":"fader", "id":1, "page":2, "executor":5, "level":45.25});
    socket.send(Message::Text(command.to_string().into()))?;
    let reply: Value = serde_json::from_str(socket.read()?.to_text()?)?;
    if reply["status"] != "sent" {
        return Err(format!("API zgłosiło błąd: {reply}").into());
    }
    socket.close(None)?;
    Ok(())
}
```

## Kompilacja

Na Windows użyj Rust MSVC i Visual Studio Build Tools z komponentami C++ oraz Windows SDK. W tym katalogu uruchom:

```powershell
cargo build --locked --release
cargo test --locked
```

Plik wykonywalny powstanie w target\release\dot2-midi.exe.

