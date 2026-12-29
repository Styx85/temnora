# Plan

**Ziel:** Tomela DICOM Viewer ist ein performanter, offener, betriebssystemunabhängiger DICOM-Betrachter
(Rust, GTK4, libadwaita). Bedienideen wie bei schnellen Windows-Betrachtern, aber eigener Name, eigene Symbole,
eigenes Aussehen. Im Zweifel geht richtige Darstellung vor Geschwindigkeit.

**Grenze:** Kein Medizinprodukt, nicht zur Befundung. Zweck sind Lehre, Forschung und eigene Bilder.

| Schritt | Inhalt | Stand |
|---|---|---|
| 1 Ansehen | Ordner öffnen, Serienliste, Blättern, Fenster, Zoom, Strecken | fertig |
| 2 Vergleichen | mehrere Serien nebeneinander, nach Lage gekoppelt blättern, Referenzlinien | offen |
| 3 MPR | axial, koronar, sagittal, schräg | offen |
| 4 PET/CT | Überlagerung, SUV, MIP | offen |
| 5 Orthanc | Studien über DICOMweb laden | offen |

## Regeln
- Testbilder sind künstlich (`src/testdaten.rs`) oder öffentlich und anonymisiert. Nie echte Patientendaten ins Repo.
- Alles, was Werte, Längen oder Seiten betrifft, braucht einen Test mit bekanntem Ergebnis.
- Was nicht sicher richtig dargestellt werden kann, wird mit einer Meldung abgelehnt, nicht geraten.
- Betriebssystemoffen (Linux, Windows, macOS), Linux/GNOME zuerst: keine Linux-Eigenheiten im Code (Pfade nur über `Path`, kein D-Bus,
  keine festen Verzeichnisse); neue Abhängigkeiten nur, wenn es sie für alle drei gibt. Was unvermeidbar
  systemabhängig ist, kommt in eine eigene Datei mit `cfg`.
- Schritt 4: SUV gegen einen unabhängigen Betrachter prüfen (Zerfallskorrektur, Einheit, Injektionszeit).

## Aufbau
- `modell.rs` Dateien lesen, Serien bilden, sortieren (nur Kopfdaten)
- `geometrie.rs` Lage im Patienten, Seitenangaben
- `bild.rs` Bildpunkte, Messwerte, Fensterung, Strecken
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
- Abgelehnt mit Meldung: Palettenfarben, 16-Bit-Farben, farbiges JPEG-LS, unkomprimiertes YBR 4:2:2
- Modality-/VOI-Tabellen werden nicht angewandt (CT dann ohne HU, Kontrast kann abweichen)
- Komprimierte Formate noch nicht mit echten Dateien geprüft
- Nur deutsch
