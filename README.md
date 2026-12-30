# Tomela

**Tomela DICOM Viewer** – schlanker DICOM-Betrachter, geschrieben in Rust mit GTK4 und libadwaita.
Bisher nur unter Linux (GNOME) getestet; Windows und macOS sind geplant.

**Kein Medizinprodukt, nicht zur Befundung bestimmt.**

![Tomela mit einem künstlichen Phantom](docs/bild.png)

## Starten
Gebraucht werden Rust, `gtk4`, `libadwaita`, `cmake` und ein C++-Compiler.

    cargo run --release -- /pfad/zum/ordner

So ist es ab Werk; alles lässt sich in den Einstellungen (Strg+Komma) ändern, auch die Fenster auf den Tasten.

## Bedienung
| Eingabe | Wirkung |
|---|---|
| Mausrad, Pfeiltasten | blättern (Bild auf/ab: 10 Bilder) |
| Linke Taste ziehen | gewähltes Werkzeug: Fenster (W), Blättern (S), Verschieben (V), Messen (M), Messkugel (K); dieselbe Taste noch einmal: zurück zum Fenstern |
| Strg + linke Taste ziehen | schnell blättern, beim Fenstern und Verschieben; die ganze Serie liegt auf knapp drei Vierteln der Höhe |
| Mittlere Taste ziehen | schnell blättern, in der MIP drehen; mit Strg verschieben |
| Rechte Taste ziehen, Strg + Mausrad | zoomen |
| Strg+Umschalt+E | Aufnahmeangaben der PET-Serie: Gerät, Rekonstruktion, Filter, Dauer |
| Doppelklick in den drei Ebenen | eine Ebene allein und wieder zurück (auch Esc) |
| K | Messkugel: ziehen legt sie an, am Rand ändern, innen verschieben. Im PET SUVmax, SUVmean, SUVpeak, Volumen und TLG; sie erscheint in CT, PET, Fusion, MIP und den drei Ebenen am selben Ort |
| O, Q | im Einzelbild Ellipse oder Rechteck ziehen: Mittelwert, Streuung, kleinster und größter Wert, Fläche |
| Umschalt+W | im Einzelbild Winkel: ersten Schenkel ziehen, dann das Ende des zweiten anklicken |
| X, Punkt, Komma | Serie als Film abspielen (oder die MIP drehen), schneller, langsamer |
| Strg+I | alle DICOM-Felder des Bildes, mit Suche |
| Strg+R, Strg+H | Einzelbild nach rechts drehen, links und rechts spiegeln (mit Umschalt: nach links, oben und unten); Strg+0: wie aufgenommen |
| E, Umschalt+E, C | CT nur zur Ansicht: Rauschen leicht oder stark mindern, Kanten an Knochen und Kalk anheben (drei Ebenen und Felder) |
| F | Körper einpassen, die MIP wieder von vorn; noch einmal: ganze Aufnahme |
| Doppelklick | Feld auf den ganzen Monitor und wieder zurück (auch Esc); im Einzelbild einpassen |
| Klick auf Fensterwerte oder Farbskala | in den Feldern: CT-Fenster, SUV-Bereiche und Farbtabellen zur Auswahl |
| Serie aus der Liste ziehen | in das Feld legen, auf dem sie losgelassen wird |
| F5 bis F8 | CT: Weichteil, Lunge, Knochen, Leber; PET: SUV 0 bis 3, 5, 10, 15 |
| 1 bis 7, 0 | alle CT-Fenster (beim PET 1 bis 5: SUV-Bereiche), Vorgabe der Datei |
| H | Fenstergrenzen von Hand, auch die untere beim PET |
| N | weich vergrößern oder einzelne Bildpunkte zeigen |
| I / T / P | umkehren / Beschriftung / Patientendaten |
| M | Strecke; in Feldern und drei Ebenen dort zu sehen, wo beide Enden in der Schicht liegen |
| Entf | Messungen im Bild löschen, in Feldern und drei Ebenen die sichtbaren unter dem Zeiger; Strg+Z holt sie zurück |
| R | drei Ebenen (MPR), Umschalt+R stellt sie gerade |
| D, B | CT Weichteil und Lunge, CT und PET nebeneinander (mit Umschalt: ein Feld mehr) |
| U, Umschalt+U | CT, PET und Fusion; Fusion groß |
| A, Umschalt+A | CT, PET, Fusion und MIP; PET und MIP |
| Umschalt + linke Taste ziehen | in der Fusion das CT fenstern (ohne Umschalt das PET), in der MIP drehen |
| Mausrad in der MIP, X | drehen, von selbst drehen |
| + und - | Deckkraft der Überlagerung |
| G | gekoppelte Felder lösen und wieder koppeln |
| F9 | Serienliste ein und aus |
| F11 | Vollbild ohne Leisten des Systems |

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
