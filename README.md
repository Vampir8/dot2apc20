# dot2 MIDI

**Akai APC20 / APC40 → dot2 Web Remote**

Natywna aplikacja dla Windows, napisana w Rust i GPUI. Wywodzi się ze skryptu Node.js `dot2apc20.js` do sterowania dot2 z Akai APC20. Rozwija pomysł o graficzny podgląd kontrolerów i korzysta z mapowania APC20 oraz APC40 rozwijanego w skrypcie `dot2apc60.js`.

[Pobierz dot2 MIDI dla Windows](https://github.com/Vampir8/dot2apc20/releases/tag/v0.1.2) · [Instrukcja i API](rust-bridge/README.md)

![Okno dot2 MIDI 0.1.2 z kolorowymi padami APC20 i APC40](docs/dot2-midi.jpg)

*Podgląd aplikacji z demonstracyjnymi danymi MIDI i stanami executorów.*

## Co potrafi

| Moduł | Funkcje |
| --- | --- |
| **dot2 MIDI** | Automatyczne wykrywanie APC20 i APC40 pierwszej generacji, ponawianie połączenia z dot2, podgląd padów i suwaków, diody zgodne ze stanem executorów i dziennik zdarzeń. |
| **API lokalne** | Aktywacja i wyłączanie executorów, wywoływanie cue, sterowanie faderami i ustawianie tempa Speed Master przez WebSocket. |

## Szybki start

1. W dot2 lub dot2 onPC włącz **Web Remote** w **Setup → Global Settings**.
2. Podłącz APC20 lub APC40 przez USB. Zamknij inne programy zajmujące porty kontrolera.
3. Uruchom `dot2-midi.exe` z wydania dla Windows. Aplikacja domyślnie próbuje połączyć się z lokalnym dot2 onPC pod `ws://127.0.0.1:80/`. Adres i hasło można zmienić w oknie.

## Budowanie

Wymagane są Rust dla Windows (MSVC), Visual Studio Build Tools z C++ i Windows SDK.

```powershell
cargo build --locked --release --manifest-path rust-bridge/Cargo.toml
```


## Wcześniejsza wersja Node.js

[Oryginalny skrypt dot2apc20.js](dot2apc20.js) · [Skrypt dot2apc60.js dla APC20 i APC40](dot2apc60.js) · [Oryginalna instrukcja Node.js](docs/node-js.md)

---

**English.** dot2 MIDI is a Windows bridge for Akai APC20 and first-generation APC40 controllers. It evolved from the Node.js scripts in this repository.
