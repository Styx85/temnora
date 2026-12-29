# Tomela

**Tomela DICOM Viewer** – schlanker DICOM-Betrachter, geschrieben in Rust mit GTK4 und libadwaita.
Bisher nur unter Linux (GNOME) getestet; Windows und macOS sind geplant.

**Kein Medizinprodukt, nicht zur Befundung bestimmt.**

![Tomela mit einem künstlichen Phantom](docs/bild.png)

## Starten
Gebraucht werden Rust, `gtk4`, `libadwaita`, `cmake` und ein C++-Compiler.

    cargo run --release -- /pfad/zum/ordner

## Bedienung
| Eingabe | Wirkung |
|---|---|
| Mausrad, Pfeiltasten | blättern (Bild auf/ab: 10 Bilder) |
| Linke Taste ziehen | gewähltes Werkzeug: Fenster (W), Verschieben (V), Messen (M) |
| Mittlere Taste ziehen | verschieben |
| Rechte Taste ziehen, Strg + Mausrad | zoomen |
| Strg+Umschalt+E | Aufnahmeangaben der PET-Serie: Gerät, Rekonstruktion, Filter, Dauer |
| F | einpassen, die MIP wieder von vorn |
| Doppelklick | im Einzelbild einpassen |
| 1 bis 5, 0 | CT-Fenster, Vorgabe der Datei |
| I / T / P | umkehren / Beschriftung / Patientendaten |
| Entf | Messungen im Bild löschen |
| R | drei Ebenen (MPR), Umschalt+R stellt sie gerade |
| D, B | CT Weichteil und Lunge, CT und PET nebeneinander (mit Umschalt: ein Feld mehr) |
| U, Umschalt+U | CT, PET und Fusion; Fusion groß |
| A, Umschalt+A | CT, PET, Fusion und MIP; PET und MIP |
| Umschalt + linke Taste ziehen | in der Fusion das CT fenstern (ohne Umschalt das PET), in der MIP drehen |
| Mausrad in der MIP, X | drehen, von selbst drehen |
| + und - | Deckkraft der Überlagerung |
| G | gekoppelte Felder lösen und wieder koppeln |
| F9 | Serienliste ein und aus |

## Entwickeln
    cargo test
    cargo run --example testdaten -- /tmp/phantom   # künstliche Bilder

## Lizenz
[AGPL-3.0-or-later](LICENSE). Kurz gesagt (maßgeblich ist der Lizenztext):

- Jeder darf Tomela nutzen, ändern, verkaufen und Service dafür anbieten, auch Firmen.
- Forschung und Lehre sind ausdrücklich erlaubt, auch an Kliniken, in Firmen und in bezahlten Studien.
  Ergebnisse, Bilder und Messdaten fallen nicht unter die Lizenz und müssen nicht offengelegt werden.
- Wer eine geänderte Fassung weitergibt oder über ein Netzwerk nutzen lässt, muss den Nutzern den Quellcode
  unter derselben Lizenz geben. So haben alle etwas von neuen Funktionen.
- Verbesserungen sind im Hauptprojekt willkommen, siehe [CONTRIBUTING.md](CONTRIBUTING.md).

**Medizinprodukt:** Dieses Projekt ist keines. Ein Hersteller darf eine eigene Fassung als Medizinprodukt
zertifizieren und vertreiben. Die Zertifizierung gilt dann nur für seine Fassung, und er trägt dafür die Verantwortung.
