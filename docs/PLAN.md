# Plan

**Ziel:** Tomela DICOM Viewer ist ein performanter, offener, betriebssystemunabhängiger DICOM-Betrachter
(Rust, GTK4, libadwaita). Bedienideen wie bei schnellen Windows-Betrachtern, aber eigener Name, eigene Symbole,
eigenes Aussehen. Im Zweifel geht richtige Darstellung vor Geschwindigkeit.

**Grenze:** Kein Medizinprodukt, nicht zur Befundung. Zweck sind Lehre, Forschung und eigene Bilder.

| Schritt | Inhalt | Stand |
|---|---|---|
| 1 Ansehen | Ordner öffnen, Serienliste, Blättern, Fenster, Zoom, Strecken | fertig |
| 2 PACS | Studien suchen und laden: zuerst DICOMweb, dann klassisches DICOM; Zwischenspeicher | offen |
| 2b Import und Senden | Bilder von CD, USB, Ordner, QR-Code übernehmen, Patientendaten zuordnen, ans PACS senden | offen |
| 3 Vergleichen | mehrere Serien nebeneinander, nach Lage gekoppelt blättern, Referenzlinien | offen |
| 4 MPR | axial, koronar, sagittal, schräg | offen |
| 5 PET/CT | Überlagerung, SUV, MIP | offen |

## Bildquellen
Tomela ist in erster Linie ein Betrachter für PACS und hat **keine eigene Datenbank** (auch kein PostgreSQL).
Wer lokal ein Archiv will, nimmt Orthanc; das kann selbst PostgreSQL nutzen.

- **DICOMweb** (QIDO-RS suchen, WADO-RS laden): zuerst, Gegenstelle zum Testen ist ein lokales Orthanc
- **Klassisches DICOM** (C-FIND, C-GET, C-MOVE): danach, für PACS ohne DICOMweb. C-MOVE braucht einen eigenen
  Empfänger, und das PACS muss Tomela kennen (AE-Titel, Port)
- **Ordner und Dateien**: bleiben, etwa für CDs und Exporte
- **Zwischenspeicher auf der Platte**: begrenzt, löschbar, abschaltbar, denn dort liegen Patientendaten
- Ins PACS kommt nur etwas durch ausdrückliches Senden (siehe unten); Tomela ändert und löscht dort nichts Vorhandenes
- Zugangsdaten gehören in den Schlüsselbund des Betriebssystems, nie in Klartextdateien; TLS-Zertifikate werden geprüft
- Getestet wird nur mit künstlichen oder öffentlichen, anonymisierten Bildern, nie gegen ein Klinik-PACS
- Eine Liste „zuletzt geöffnet“ käme später höchstens als kleine SQLite-Datei

## Import und Senden (Schritt 2b)
Fremde Aufnahmen übernehmen und unter dem richtigen Patienten ins eigene PACS geben.

- **Quellen:** CD/DVD und USB (mit `DICOMDIR`, sonst Ordner durchsuchen), Ordner, ZIP, QR-Code oder Link.
  Bei QR-Codes unterscheiden sich die Anbieter (Portal, Kennwort, Ablaufzeit): erst klären, welche gebraucht werden.
  Adresse vor dem Öffnen anzeigen, nichts ungefragt laden, keine Programme vom Datenträger starten.
- **Zuordnen:** Patient oder Auftrag im PACS bzw. in der Arbeitsliste (C-FIND, MWL, QIDO-RS) suchen und die Kopfdaten
  daran anpassen (Name, Patienten-ID, Geburtsdatum, Geschlecht, Auftragsnummer). Vorbild: IHE-Profil
  „Import Reconciliation Workflow“; vor dem Bauen nachlesen.
- **Sicher gegen Verwechslung:** alt und neu nebeneinander zeigen, bei abweichendem Geburtsdatum oder Geschlecht warnen,
  ausdrücklich bestätigen lassen. Nie automatisch zuordnen.
- **Original bleibt unverändert:** geändert wird nur eine Kopie; die alten Werte stehen in der
  Original Attributes Sequence (0400,0561). Bildpunkte, Lage und Umrechnung bleiben immer unangetastet.
- **Senden:** C-STORE (klassisch) und STOW-RS (DICOMweb), je Bild mit Ergebnis; ein Fehlschlag wird deutlich gemeldet
  und lässt sich wiederholen. Wenn das PACS es kann, Eingang bestätigen lassen (Storage Commitment).
- **Empfangen:** C-STORE-Empfänger wird für C-MOVE ohnehin gebraucht; nur eingeschaltet, wenn nötig.
- Protokoll, was wann wohin gesendet und geändert wurde. Es enthält Patientendaten und bleibt lokal.

## DICOM-Standard
Maßgeblich ist die aktuelle Fassung: <https://www.dicomstandard.org/current>. Im Zweifel dort nachlesen, nicht raten,
und die Stelle im Code oder Test nennen (z. B. „PS3.3 C.7.6.2“).

| Teil | Wofür |
|---|---|
| PS3.3 | Aufbau der Bilder: Lage, Pixelabstand, Fensterung, PET-Werte |
| PS3.4 | Suchen und Abrufen (C-FIND, C-GET, C-MOVE) |
| PS3.5, PS3.6 | Kodierung, komprimierte Formate, Verzeichnis der Felder |
| PS3.7, PS3.8 | Nachrichten und Netzwerk für klassisches DICOM |
| PS3.15 | Sicherheit (TLS), Anonymisierung |
| PS3.18 | DICOMweb |

### Fernziel: alles, was ein Betrachter braucht
Bis dahin gilt: Nicht Unterstütztes wird mit Meldung abgelehnt, nie falsch oder stillschweigend unvollständig gezeigt.

1. **Alle Bildformate:** Palettenfarben, 16-Bit-Farben, YBR 4:2:2, Modality-/VOI-Tabellen, alle üblichen Kompressionen
   (JPEG, JPEG-LS, JPEG 2000, HTJ2K, RLE), Videos
2. **Alle Bildarten:** CT, MR, PET, NM (planar, dynamisch, SPECT), Röntgen, Mammographie, Ultraschall, Angiographie,
   Enhanced-/Multiframe-Objekte
3. **Zusatzobjekte ansehen:** Segmentierungen, Strukturen und Dosis aus der Strahlentherapie, Presentation States,
   strukturierte Berichte, eingebettete PDFs, Registrierungen
4. **Später zu entscheiden:** EKG und andere Kurven, digitale Pathologie

Nicht vorgesehen, weil Aufgabe von PACS oder Gerät: Archivbetrieb, Arbeitslisten bereitstellen, Drucken über DICOM.

## Regeln
- Testbilder sind künstlich (`src/testdaten.rs`) oder öffentlich und anonymisiert. Nie echte Patientendaten ins Repo.
- Alles, was Werte, Längen oder Seiten betrifft, braucht einen Test mit bekanntem Ergebnis.
- Was nicht sicher richtig dargestellt werden kann, wird mit einer Meldung abgelehnt, nicht geraten.
- Betriebssystemoffen (Linux, Windows, macOS), Linux/GNOME zuerst: keine Linux-Eigenheiten im Code (Pfade nur über `Path`, kein D-Bus,
  keine festen Verzeichnisse); neue Abhängigkeiten nur, wenn es sie für alle drei gibt. Was unvermeidbar
  systemabhängig ist, kommt in eine eigene Datei mit `cfg`.
- Schritt 5: SUV gegen einen unabhängigen Betrachter prüfen (Zerfallskorrektur, Einheit, Injektionszeit).

## Aufbau
- `modell.rs` Dateien lesen, Serien bilden, sortieren (nur Kopfdaten)
- `geometrie.rs` Lage im Patienten, Seitenangaben
- `bild.rs` Bildpunkte, Messwerte, Fensterung, Strecken
- `datenstrom.rs` Kopfdaten komprimierter Bilder gegen die DICOM-Felder prüfen
- `tabelle.rs` Umrechnungs- und Kontrasttabellen, Farbpaletten
- `lader.rs` Vorausladen in Arbeitsfäden, Speicher begrenzt auf 1,5 GB
- `ansicht.rs` Bildfläche, `hauptfenster.rs` Fenster, Liste, Aktionen

## Windows
Noch nie unter Windows gebaut oder gestartet. GTK4 und libadwaita gibt es dort über MSYS2 oder gvsbuild. Offen:
- `windows_subsystem = "windows"` in `main.rs`, sonst öffnet sich ein Konsolenfenster
- Symbole: `folder-open`, `sidebar-show` und `open-menu` kommen aus dem Adwaita-Thema, also mitliefern oder selbst einbetten
- Paket mit allen GTK-Bibliotheken, App-Symbol und Dateizuordnung für `.dcm`
- Pfade mit Umlauten, Netzlaufwerke und lange Pfade prüfen

## Vor der Veröffentlichung
- Name „Tomela“ bei DPMA und EUIPO direkt prüfen, auch ähnlich klingende Marken

## Bekannte Lücken
- Abgelehnt mit Meldung: segmentierte Farbpaletten, YBR mit mehr als 8 Bit, YBR 4:2:0, Graustufenbilder mit Farbüberlagerung,
  JPEG mit 12 Bit, 32 Bit in Big Endian, abweichende Bildmaße im Datenstrom,
  verlustfreies JPEG mit Neustartmarken, JPEG 2000 mit widersprüchlichen Angaben zu Vorzeichen oder Farbe
- Nur mit Hinweis im Bild: Overlays (Gruppe 60xx) und Blendenmasken (Shutter) fehlen, unbrauchbare Kontrasttabelle,
  unklare Farben in JPEG, Tabelle zur Strahlintensität (LOG, DISP) nicht angewandt
- Gibt eine Datei mehrere Fenster oder Kontrasttabellen vor, gilt die erste; Fenster geht vor Tabelle
- JPEG, JPEG-LS: mit selbst erzeugten Datenströmen geprüft; JPEG 2000, HTJ2K, RLE und JPEG verlustfrei noch gar nicht,
  echte Klinikdateien bei keinem Verfahren
- Nur deutsch
