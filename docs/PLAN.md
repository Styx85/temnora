# Plan

**Ziel:** Temnora DICOM Viewer ist ein performanter, offener, betriebssystemunabhängiger DICOM-Betrachter
(Rust, GTK4, libadwaita). Bedienideen wie bei schnellen Windows-Betrachtern, aber eigener Name, eigene Symbole,
eigenes Aussehen. Im Zweifel geht richtige Darstellung vor Geschwindigkeit.

**Grenze:** Kein Medizinprodukt, nicht zur Befundung. Zweck sind Lehre, Forschung und eigene Bilder.

| Schritt | Inhalt | Stand |
|---|---|---|
| 1 Ansehen | Ordner öffnen, Serienliste, Blättern, Fenster, Zoom, Strecken | fertig |
| 2 PACS | Studien suchen und laden: zuerst DICOMweb, dann klassisches DICOM; Zwischenspeicher | begonnen (DICOMweb) |
| 3 Volumen, SUV, VOI | geprüftes Volumen aus Schichten, SUV nach Körpergewicht, Messen im Volumen | fertig bis auf Handprüfung und Vergleich mit einem etablierten Programm |
| 3b Eigene PET-Angaben | Injektion, Nuklid, Gewicht, Größe, Aktivität je Serie ändern | fertig bis auf Handprüfung |
| 4 MPR | axial, koronar, sagittal, schräg | fertig bis auf Messen in der MPR und Handprüfung |
| 5 PET/CT-Überlagerung | gekoppelte Felder (5a), Fusion, MIP, Farbtabellen (5b), Hängeprotokolle und mehrere Monitore (5c) | 5a und 5b nutzbar: gekoppelte Felder, Fusion, drehbare PET-MIP |
| 6 Werkzeuge für den Alltag | Flächen, Winkel, Drehen und Spiegeln, Film, alle DICOM-Felder | fertig |
| 7 Import und Senden | Bilder von CD, USB, Ordner, QR-Code übernehmen, Patientendaten zuordnen, ans PACS senden | offen |
| 8 Vergleichen | mehrere Serien nebeneinander, nach Lage gekoppelt blättern, Referenzlinien | offen |
| 9 Ausgeben | Bilder, Film, Drucken, DICOM-Export, Anonymisieren | offen |
| 10 3D und Spezielles | Volumendarstellung, Zeitkurven, DSA, Tomosynthese | offen |

Einzelheiten stehen unter „Funktionen je Schritt“.

## Zwischenziel: PET/CT vollständig ansehen und ausmessen
Vom Nutzer bestätigt; kommt vor dem Fernziel. Umfasst die Schritte 3 bis 5 in dieser Reihenfolge: Volumen, SUV, VOI,
dann MPR, Fusion, MIP. Erreicht, wenn alles davon geht:
- [x] PET und CT einer Untersuchung zusammen öffnen, Schichten gekoppelt
- [ ] MPR axial, koronar, sagittal
- [x] Fusion mit Farbtabelle und Deckkraft; nur bei gleicher Frame of Reference UID, sonst deutlicher Hinweis
- [x] CT, PET und Fusion im Gleichlauf nebeneinander, auch zwei CT-Fenster (Weichteil und Lunge)
- [x] Drehbare PET-MIP
- [x] SUV mit allen Pflichttests, auch Decay Correction NONE über mehrere Betten
- [x] VOI (Kugel, Isokontur, feste Schwelle) mit SUVmax, SUVmean, SUVpeak, Volumen und TLG
- [ ] Klick auf MIP oder Schicht springt in allen Ansichten an dieselbe Stelle

**Abnahme:**
1. Künstliches PET/CT-Phantom mit bekannten Werten und Positionen und verschiedenen Voxelgrößen in PET und CT:
   Werte, Volumen und Lage stimmen in jeder Ansicht
2. Vergleich derselben Bilder mit einem etablierten Programm; Abweichungen erklären, nicht wegrunden

Keine echten Patientendaten ins Repo, auch nicht als Ergebnis oder Bildschirmfoto.

## Bildquellen
Temnora ist in erster Linie ein Betrachter für PACS und hat **keine eigene Datenbank** (auch kein PostgreSQL).
Wer lokal ein Archiv will, nimmt Orthanc; das kann selbst PostgreSQL nutzen.

- **DICOMweb** (QIDO-RS suchen, WADO-RS laden): zuerst, Gegenstelle zum Testen ist ein lokales Orthanc
- **Klassisches DICOM** (C-FIND, C-GET, C-MOVE): danach, für PACS ohne DICOMweb. C-MOVE braucht einen eigenen
  Empfänger, und das PACS muss Temnora kennen (AE-Titel, Port)
- **Ordner und Dateien**: bleiben, etwa für CDs und Exporte
- **Zwischenspeicher auf der Platte**: begrenzt, löschbar, abschaltbar, denn dort liegen Patientendaten
- Ins PACS kommt nur etwas durch ausdrückliches Senden (siehe unten); Temnora ändert und löscht dort nichts Vorhandenes
- Zugangsdaten gehören in den Schlüsselbund des Betriebssystems, nie in Klartextdateien; TLS-Zertifikate werden geprüft
- Getestet wird nur mit künstlichen oder öffentlichen, anonymisierten Bildern, nie gegen ein Klinik-PACS
- Eine Liste „zuletzt geöffnet“ käme später höchstens als kleine SQLite-Datei

## Funktionen je Schritt
Die ersten fünf Werkzeuge in Schritt 6 sind fest gewünscht. Der Rest stammt aus einem Vergleich mit den
Funktionslisten von RadiAnt; die Einordnung ist ein Vorschlag. Übernommen werden nur Funktionen und Bedienideen,
nicht Name, Symbole, Texte oder Aussehen.

### Schritt 2: PACS
- Suche auch nach Modalität, Untersuchung, Auftragsnummer und Arzt; gespeicherte Suchen
- Alle Studien eines Patienten; einzelne Serien laden; schon während des Ladens ansehen
- Ladeliste mit Abbruch je Studie; Verbindungstest (bei klassischem DICOM C-ECHO)
- Studien empfangen, die das PACS schickt (C-STORE-Empfänger), nur von erlaubten Gegenstellen

### Schritt 3: Volumen, SUV, VOI
Auf Wunsch weit nach vorne gezogen. Reihenfolge fest, jeder Teil setzt den vorigen voraus:
1. **Volumen:** Schichten einer Serie zusammensetzen und prüfen: gleiche Ausrichtung, gleicher Abstand, keine fehlenden
   oder doppelten Schichten, gleiche Einheit. Sonst kein Volumen, mit Begründung.
2. **SUV** nach Körpergewicht (SUVbw), auch am Mauszeiger und im Fenster; Fenstervorgaben für PET
3. **VOI im Volumen:** frei setzbare Kugel; darin wahlweise alles, eine Isokontur (z. B. 41 % vom Maximum) oder eine
   feste SUV-Schwelle. Ausgabe: SUVmax, SUVmean, SUVpeak, Volumen in ml, TLG

Stand: alle drei Teile eingebaut (`tests/volumen.rs`, `tests/suv.rs`, `tests/voi.rs`, `tests/bedienung.sh`).

Festgelegt, weil die Vorgaben es offen ließen:
- PET mit SUV beginnt mit SUV 0 bis 5, viel Aktivität dunkel; Tasten 1 bis 5 für andere Fenster, 0 für die Datei
- Bezugszeitpunkt bei START wird aus Zerfallsfaktor und Frame Reference Time bestimmt; widersprechen sie sich um
  mehr als 1 % im SUV, gibt es keinen. Begründung und Quellen stehen in `suv.rs`
- Ein Bildpunkt gehört zur Kugel, wenn seine Mitte darin liegt. Kleine Kugeln weichen deshalb von 4/3·π·r³ ab
- SUVpeak: Die Mitte der 1-cm³-Kugel wird im abgegrenzten Gebiet in Schritten bis 1 mm gesucht, nicht nur auf
  Bildpunktmitten. Kein Punkt außerhalb der gesetzten Kugel zählt mit; ist es am Rand heißer, steht das dabei.
  Es ist SUVbw, also kein PERCIST-Wert (dort SUL)
- Eine Isokontur nimmt alles über der Schwelle in der Kugel. Getrennte Gebiete werden gezählt und genannt

Offen:
- Von Hand prüfen: Kugel setzen, am Rand vergrößern, im Inneren verschieben, Menü „Messkugel“, Lesbarkeit
- Echte PET-Dateien von Siemens und GE, echte Daten ohne Zerfallskorrektur; Vergleich mit einem etablierten Programm

Geprüft an einer echten, namenlosen PET/CT-Untersuchung (nicht im Repo), gegen
eine eigene Rechnung in Python direkt aus den Dateien:
- Alle 7 Serien ergeben ein Volumen, auch sagittale und koronale; PET und CT im selben Bezugssystem
- SUV aus Aktivität, Zeit und Gewicht weicht 0,005 % vom Faktor des Herstellers ab; fehlende Angaben richtig abgelehnt
- Kugel: Punktzahl, Maximum, Mittel und 41-%-Gebiet gleich, bis auf Punkte genau auf der Oberfläche (bis 3 von 910).
  SUVpeak dort nicht nachgerechnet

Außerdem offen:
- SUV aus Mehrbilddateien (Enhanced PET); bisher mit Begründung abgelehnt
- SUV: Fehlen bei einer Teilserie die Frame Reference Times und trifft die Series Time zufällig die falsche Deutung
  des Zerfallsfaktors, bleibt bei Aufnahmen ab 10 min ein Fehler von 3 bis 6 % unbemerkt
- Schwelle frei eingeben; eingeschlossene Bildpunkte im Bild zeigen; Fläche in einer Schicht

„VOI“ meint hier das Messvolumen (volume of interest), nicht die VOI-Tabellen der Norm (Kontrast).

### Schritt 3b: Angaben zur PET-Serie ändern (vor MPR)
Stand: eingebaut (`eigene.rs`, `angaben.rs`, Strg+E). Halbwertszeiten und Positronenanteile nach LNHB/DDEP; Y-86 fehlt dort
und deshalb auch hier. Offen: Geschlecht (kommt mit SUL), Dateien mit fertigen SUV (GML, Philips ohne Umrechnung in
Bq/ml) sind nicht änderbar; von Hand prüfen. Zahlen folgen der Ländereinstellung
des Systems (`zahlen.rs`); unter Windows und macOS noch ungeprüft, macOS meldet beim Start aus dem Finder
möglicherweise nur „C“. Ist das gewählte Nuklid das der Datei (Halbwertszeit bis 1 % anders), bleibt
deren Halbwertszeit gültig, weil sie schon in den Messwerten steckt.

Wunsch: „man sollte injectionszeitpunkt und nuklid sowie größe und gewicht für die serie editieren können“

Änderbar je Serie: Injektion (Datum und Uhrzeit), Nuklid (Halbwertszeit aus belegter Tabelle), Größe, Gewicht. Dazu, weil
es zusammengehört: injizierte Aktivität in MBq, Restaktivität der Spritze mit Messzeit, Geschlecht (nur für SUL).
- Die Datei bleibt unverändert. Eigene Werte liegen getrennt und lassen sich einzeln auf den Dateiwert zurücksetzen
- Der Dialog zeigt Dateiwert und eigenen Wert nebeneinander, dazu vorab den alten und neuen SUV-Faktor
- Gilt ein eigener Wert, steht an jedem SUV dauerhaft „SUV mit geänderten Angaben“, auch in späteren Ausgaben
- Messungen, VOI und Isokonturen rechnen sofort neu. Größe ändert SUVbw nicht, nur SUL und BSA; das steht im Dialog
- Ablehnen oder deutlich warnen: Injektion nach der Aufnahme, unglaubwürdige Aktivität je kg, Gewicht oder Größe
  außerhalb sinnvoller Grenzen. Die Zeitzone klar benennen
- Anderes Nuklid: Hat das Gerät schon mit einer anderen Halbwertszeit korrigiert (START, ADMIN), diese Korrektur
  nachweisbar herausrechnen und neu anwenden, sonst ablehnen. Auch der Positronenanteil steckt in der Kalibrierung:
  Radionuclide Positron Fraction (0018,1076). Im Standard nachlesen; nie still falsch rechnen
- Damit lösbar: Cu-64 mit ADMIN ohne Injektionsdatum, fehlendes Gewicht, unklare Zeitzone
- Eigene Werte sind Patientendaten: nur für die laufende Sitzung merken, dauerhaft erst mit einer Datenbank
- Tests mit unabhängigen Prüfwerten, darunter falsches Gewicht, Injektion am Vortag, F-18 fälschlich als Ga-68 bei START
  über zwei Betten. Danach Gegenprüfung

### Schritt 4: MPR
Stand: Drei gekoppelte Ebenen eingebaut (Taste R; `mpr.rs`, `mpransicht.rs`): Klick setzt den gemeinsamen Punkt, Linien
sind ziehbar, dicke Schichten als Mittelwert, MIP oder MinIP, SUV-Faktor je Schicht vor dem Mischen. Griffe an den
Linien drehen die beiden anderen Ebenen, Umschalt+R stellt sie gerade. Messkugeln gehen auch hier
(`src/mpransicht/kugeln.rs`). Strecken ebenso
(`src/strecken.rs`); in Schichten über 5 mm steht „in der Projektion“ dabei, denn die Tiefe ist dort nicht zu sehen. Wer
beim Ziehen blättert, verwirft die Strecke. Offen: Flächen und Winkel in der MPR, Handprüfung.
Grenze: Schräg liegende Schnitte sind interpoliert (steht am Bild), kleine Spitzen können niedriger erscheinen; SUVmax misst
die Messkugel an den Originalwerten. Am echten Fall gegen die Rekonstruktionen des Geräts geprüft:
Seiten und Richtungen gleich, in der Bildebene kein Versatz über 0,25 mm. Quer zur Schicht liegt das Gerät rund 1 mm
daneben, vermutlich gibt es den Rand statt der Mitte seiner Schicht an.
- Dicke Schichten mit MIP, MinIP oder Mittelwert; Schnittpunkt zwischen den Ansichten gekoppelt

**Feinere Übergänge zwischen dicken CT-Schichten** (`src/zwischenlagen.rs`, Wunsch vom 31.12.2026): kubisch aus vier
Schichten (Keys 1981), nie über die beiden Nachbarwerte hinaus. Schalter im Menü „CT-Bild verbessern“, ab Werk aus, nur in
den drei Ebenen, nur CT mit 2 bis 5,5 mm Schichtabstand; steht im Bild, Messwerte aus dem linearen Original. An zwei dünnen
Thorax-CT, zu 3 und 5 Schichten gemittelt, 12 bis 16 % weniger Kantenfehler als linear (`examples/zwischenlagen.rs`).
Verworfen: Normmodell (ergänzt normale Anatomie, wo ein Befund liegen könnte), formbasiert (kleine Herde verschwinden),
Zuordnung benachbarter Schichten (kann zwei Herde zu einem Strang verbinden; Prototyp in f72cc5b), gelernte
Super-Resolution. Pflichttests: Schichten unverändert, nichts über den Nachbarwerten, Messwert ohne Änderung. Offen:
ärztliche Beurteilung, überlappende Schichten, Kopf und Becken.

### Schritt 5: PET/CT-Überlagerung
**5a, zuerst: mehrere Felder im Gleichlauf** (Grundlage der Fusion, nach den schrägen Ebenen).
Stand: CT Weichteil und Lunge (D, mit Knochen Umschalt+D), CT und PET (B, mit Lungenfenster Umschalt+B), G löst die
Kopplung, ein Klick in die Serienliste belegt das aktive Feld. Beschreibung in `src/anordnung.rs`, Felder in
`src/felder.rs`. Messkugeln gibt es auch in den Feldern
(`src/felder/kugeln.rs`), dieselben wie in der Einzelansicht. Strecken auch
(`src/strecken.rs`). Offen: Filter je Feld, Flächen und Winkel in den Feldern.
Entschieden: Von mehreren PET geht das mit berechenbarem SUV vor. Nennt sich keine Serie nach der Lunge, bietet Temnora
eine mit anderem Faltungskern an und nennt nur das Kürzel, denn es ist je Hersteller verschieden.
Tempo (Release, FX-8350): drei Felder zusammen im Median 18 ms je Schritt.
- 1, 2, 3 oder 4 Felder. Jedes hat Serie, Ebene, Fenster, Farbtabelle und Filter für sich. Dieselbe Serie darf mehrfach
  stehen, ihr Volumen liegt nur einmal im Speicher
- Anordnungen auf Knopfdruck: „CT Weichteil | CT Lunge“ (auch mit Knochen) und CT neben PET zuerst, denn das geht ohne
  Fusion; dann „CT | PET | Fusion“ und „CT | PET | Fusion | MIP“
- Passende Serien vorschlagen: gleiche Untersuchung, gleiche Frame of Reference, axial, schwächungskorrigiertes PET vor
  unkorrigiertem; immer von Hand änderbar. Eine eigene Lungenkern-Serie anbieten, aber nicht still tauschen, denn sie
  deckt oft weniger ab
- Kopplung nach Ort im Patienten in mm, nie nach Bildnummer. Führend ist das Feld unter dem Zeiger. Hat eine Serie dort
  nichts, bleibt ihr Feld leer mit Hinweis, statt die nächste Schicht zu zeigen
- Gemeinsam: Blättern, Zoom (gleiche mm je Bildschirmpunkt), Verschieben, Fadenkreuz. Getrennt: Fenster. Mit einer Taste
  lösbar, der Zustand ist sichtbar
- Ohne gleiche Frame of Reference nicht von selbst koppeln, sondern hinweisen; von Hand nur deutlich gekennzeichnet
- In jedem Feld: Fensterwerte und Einheit, SUV-Hinweis, „geschärft“
- Von Anfang an so angelegt, dass 5c nichts umbauen muss:
  - Eine Anordnung ist eine Beschreibung, kein festes Layout: ein oder mehrere Fenster, darin ein Raster von Feldern, je
    Feld Rolle (CT Weichteil, CT Lunge, PET, Fusion, MIP), Ebene, Fenster, Farbtabelle und Kopplungsgruppe. Die
    Anordnungen oben sind die ersten Beispiele
  - Kopplung, Volumen und Zwischenspeicher gehören zur Anwendung, nicht zu einem Fenster. Werkzeug und Tasten gelten in
    jedem Fenster
  - Felder dürfen ungleich groß sein (Fusion groß, CT und PET klein), damit ein großer Monitor genutzt wird
- Alle Felder zugleich aktualisieren, keines läuft nach; Zeit mit drei Feldern messen
- Tests (künstlich): verschiedene Schichtdicken, Bildfelder und Startlagen; Blättern in beide Richtungen aus jedem Feld;
  Rand ohne Gegenstück; umgekehrte Schichtfolge; andere Frame of Reference
- Von Hand am echten Prüffall (nicht im Repo): Ganzkörper-CT, PET und Lungenserie

**Bedienung der Felder nach dem ersten Ausprobieren**
- Fenster aus dem CT- und dem PET-Feld gelten sofort auch in der Fusion. Fenstern in der Fusion wirkt nur dort, die MIP
  behält ihr eigenes
- PET und andere Bilder der Nuklearmedizin (NM): Mit der Maus wandert nur die obere Grenze, die untere bleibt auf 0 oder
  auf dem Wert, der von Hand eingegeben wurde (H)
- F5 bis F8 schalten feste Fenster: im CT Weichteil, Lunge, Knochen, Leber, im PET SUV 0 bis 3, 5, 10, 15
- Alle Bilder werden für die Anzeige weich vergrößert (N schaltet um): in Feldern und MPR kubisch in den Messwerten, vor
  dem Fenstern und Einfärben, im Einzelbild in den Graustufen; nie über oder unter die benachbarten Messpunkte. Zeigerwert und Messungen kommen weiter aus den Messpunkten
- Felder beginnen auf den Körper eingepasst statt auf das Bildfeld (`Volumen::koerper`, im Zweifel zu groß); F noch einmal
  zeigt die ganze Aufnahme.
  Vermutet und an echten Fällen zu prüfen: Schmale, abgesetzte Teile (Arme, Kinder) könnten am Rand abgeschnitten sein
- Farbskala mit Zwischenwerten und Einheit in jedem Feld und im Einzelbild, auch in HU
- Doppelklick zeigt ein Feld allein auf dem ganzen Monitor, der nächste (oder Esc) stellt alles wieder her
- CT-Fenster (`bild::CT_FENSTER`), genormt ist keines. Lunge -450/1600 und Mediastinum 45/400 nach der AG DRauE der
  Deutschen Röntgengesellschaft, Low-Dose-Volumen-HRCT 05.2020
  (https://gvs.bgetem.de/formulare/informationen-fuer-den-arzt/204); Leber 30/150, Knochen 400/1800, Gefäße 200/600 und
  Gehirn 40/80 nach https://radiopaedia.org/articles/windowing-ct; Weichteil 40/400 als üblicher Wert
- Farbtabellen (`src/farbtabellen.rs`) unverändert aus DICOM PS3.6, Anhang B.1. Die drei „Regenbogen“ und „Gleichmäßig“
  (in CIELAB gerechnet) sind keine Norm, sondern eigene Festlegungen und heißen nach ihren Enden
- Herzaufnahmen beginnen mit der zuletzt gewählten Farbtabelle (Wunsch vom 30.12.2026), bis dahin mit der Vorgabe. Erkannt
  nur an festen Angaben (Körperteil „HEART“ oder Code des Herzens), nicht am Seriennamen oder an der Triggerung. Die
  Stufenskala trägt den Hinweis der DGN zur Myokard-SPECT immer, bleibt aber wählbar
- Farbtabelle auch im Einzelbild und in den drei Ebenen, für PET und SPECT; CT bleibt grau

**Einstellungen: Tasten, Maus, Standardfenster**
- [x] Alle Tastenkürzel und Mausbelegungen in den Einstellungen (Strg+Komma), nach Bereichen geordnet und durchsuchbar
- [x] Jede Belegung änderbar: neue Taste drücken; Ziehen und Rad je Maustaste auch mit Strg, Umschalt, Alt; Klicks und
      Doppelklick rufen jeden Befehl
- [x] Belegte Tasten werden genannt, nie still überschrieben; einzeln und insgesamt auf Vorgabe zurücksetzen
- [x] Gilt sofort überall, bleibt nach Neustart (`~/.config/temnora/belegung.ini`), gespeichert werden nur Abweichungen
- [x] Hinweise und Menü „Fenster“ nennen die geltende Taste. Alle Vorgaben stehen in `src/belegung.rs`
- [x] Als Datei sichern und laden
- [x] Eine unlesbare Einstellungsdatei wird beiseitegelegt und gemeldet, nicht überschrieben
- [x] Beim Öffnen: SUV-Bereich, Farben für PET, SPECT und Fusion und Deckkraft wählbar
- [x] Standardfenster je Taste wählbar (CT und PET), CT-Fenster änderbar, eigene CT-Fenster und PET-Bereiche

**5b: Überlagerung und MIP**
Stand: CT, PET und Fusion (U, Fusion groß Umschalt+U), mit MIP (A, nur PET und MIP Umschalt+A), Rechenteil in
`src/farbe.rs` und `src/mip.rs`. Offen: Fusion in der MPR, andere Paare (T2 und DWI),
Tiefenabschwächung, SUV in der Flächenmessung.
Entschieden: Das PET wird genau in der CT-Ebene gerechnet und so gekennzeichnet. Es ist an der unteren Fenstergrenze
durchsichtig und wird über das untere Fünftel des Fensters deckend. Vorgabe ist die Farbtabelle „Hot Iron“ aus DICOM PS3.6. Die MIP
projiziert jeden Messpunkt selbst, statt entlang von Strahlen zu interpolieren: So bleibt das Maximum bei jedem Winkel
genau erhalten. Verschiedene Patienten werden nie gekoppelt, auch nicht von Hand.
Beschriftung, Wert und Klick der MIP gelten immer für das gezeigte Bild, auch während das nächste rechnet. Eine MIP teilt
mit den Schichten nur den Ort, nicht Zoom und Ausschnitt.
Bekannte Grenzen der MIP: Ein Punkt kann im Bild bis zu einem halben Bildpunkt neben seinem Ort liegen. Stark verkleinert
wirken kleine Herde blasser, weil die Anzeige mittelt; der Wert am Zeiger stimmt.
Die Farbskala zeigt die vollen Farben, im Bild sind sie mit der Deckkraft gemischt.
Am echten Fall: MIP von vorn gleich einer eigenen Rechnung aus den Rohdateien. Tempo (Release, FX-8350): MIP drehen im
Median 36 ms, vier Felder blättern 16 ms.
- PET und CT einer Untersuchung zusammen öffnen, Schichten nach Lage gekoppelt
- Fusion mit Farbtabelle und Deckkraft, drehbare PET-MIP; Klick springt in allen Ansichten an dieselbe Stelle
- Überlagerung auch für andere Paare (z. B. T2 und DWI), Farbtabellen
- SUVbw auch in der Flächenmessung

**Drehbare PET-MIP.** Anlass: Geräte liefern sie oft nur als Secondary Capture, und die lässt sich nicht fenstern.
- Immer selbst aus dem PET-Volumen rechnen, auch wenn die Untersuchung MIP-Bilder des Geräts enthält. Das Ergebnis sind
  Messwerte (SUV oder Bq/ml als f32), keine Grauwerte: Fenster, Farbtabelle und SUV-Skala ändern sich ohne neue
  Rechnung und bleiben beim Drehen erhalten
- SUV-Faktor je Schicht vor der Maximumsuche anwenden (bei NONE je Bett verschieden), NaN-Füllwerte auslassen,
  Voxelgröße in mm beachten
- Zu jedem Punkt den Ort des Maximums merken: Der Mauszeiger zeigt den echten Wert, ein Klick springt in allen Ansichten hin
- Drehen mit der Maus und als Film in gleichmäßigen Winkeln; Drehrichtung und Seitenangabe (R/L, A/P) stimmen immer
- Tiefenabschwächung nur für die Anzeige, voreingestellt aus und sichtbar gekennzeichnet
- Eine MIP ist nie Quelle für VOI, MTV oder TLG
- Pflichttests (künstlich): Maximum der MIP gleich Maximum des Volumens bei 0° und 90° (dazwischen Interpolation
  beachten); heißer Punkt bei 0, 90, 180 und 270° an berechneter Stelle und Seite; Fensteränderung ändert keine Werte;
  zwei Betten mit verschiedenem Faktor
- Von Hand am echten Prüffall (nicht im Repo): Übersicht von vorn gegen eine eigene Rechnung

**Aufnahmeangaben der PET-Serie zeigen** (fertig, `src/aufnahme.rs`, Strg+Umschalt+E): Rekonstruktion, Filter, Voxelgröße, Zeit pro Bett, Zeit seit Injektion.
Nur was in der Datei steht; keine Aussage zu EARL daraus ableiten. Verglichen werden alle Bilder der Serie, Unterschiede
und fehlende Angaben werden genannt. Gezeigt wird die Aufnahmedauer je Bild, denn „je Bett“ steht so nicht in der Datei.

### Schritt 5c: Hängeprotokolle und mehrere Monitore (direkt nach 5b)
Radiologische Arbeitsplätze haben mehrere Monitore oder eine große Fläche. Kommt vor den Alltagswerkzeugen; nur die
Kantenanhebung darf vorher.
1. **Mehrere Fenster**, je Monitor eines, z. B. PET links, CT Mitte, Fusion rechts
   - Regelfall: ein Vollbildfenster je Monitor, die Aufteilung darin macht Temnora mit Feldern. Kleinere Fenster schiebt
     der Nutzer selbst, unter Wayland nichts erzwingen. Kein XWayland, keine GNOME-Erweiterung als Voraussetzung
   - Ausprobiert (mutter 51.2 ohne Bildschirm, drei virtuelle Monitore, GTK 4.24): `gtk_window_fullscreen_on_monitor`
     vor `present()` trifft jeden Monitor. Auf ein Fenster, das schon Vollbild ist, wirkt es still nicht: erst
     `unfullscreen()`, auf `notify::fullscreened` warten (400 ms Pause genügten im Versuch), dann neu setzen. Danach
     immer prüfen, wo das Fenster wirklich ist
   - Vor dem Bau xdg-session-management in GTK ansehen (der Compositor merkt sich die Lage). Windows und macOS erlauben
     freies Platzieren, dort getrennt prüfen
   - Monitore an Hersteller, Modell und Anschluss wiedererkennen. Fehlt einer, die Felder auf die übrigen verteilen,
     nichts verschwinden lassen. Skalierung je Monitor beachten
   - Stand: Eigene Anordnungen gibt es schon (Einstellungen, Seite „Anordnungen“): neun Aufteilungen mit bis zu sechs
     Feldern, je Feld Rolle und Ebene, eigene Taste, wählbar als Start für PET/CT und für CT. Offen: Regeln nach
     Körperregion und Beschreibung, mehrere Fenster und Monitore
2. **Hängeprotokolle:** Anordnung speichern, benennen, auf eine Taste legen und nach Regeln wählen (Modalitäten,
   Körperregion, Beschreibung, Zahl der Monitore)
   - Rollen suchen ihre Serie nach Kern, Schichtdicke, Ebene und Schwächungskorrektur. Beschreibungen sind je Haus
     verschieden, also kann der Nutzer die Regeln ändern
   - Passt nichts oder mehreres, sichtbar anbieten statt raten. Von Hand umhängen geht immer
3. Vor dem Bau das Objekt des Standards ansehen (Hanging Protocol Storage) und prüfen, ob sich das eigene Format daran
   anlehnen lässt; Import und Export später entscheiden
4. Tests: Auswahlregeln mit künstlichen Serien, auch mehrdeutig und ohne Treffer; Kopplung über zwei Fenster; ein Monitor
   weniger als gespeichert. Geht automatisch mit `mutter --headless` und mehreren `--virtual-monitor`; nur echte
   Monitore, Skalierung und Farbe von Hand

### Schritt 6: Werkzeuge für den Alltag
**CT-Bild verbessern** (fertig für die drei Ebenen und mehrere Felder, `src/verbesserung.rs`, `src/ctbild.rs`): Rauschen
leicht (E) oder stark (Umschalt+E) mindern, Kanten anheben (C), ab Werk aus. Das Einzelbild bleibt wie aufgenommen:
Dort teilt die Taste die Fläche, links verbessert, rechts das Original (Wunsch vom 30.12.2026, `anordnung::vergleich`).
Beide Seiten zeigen dieselbe Schicht und immer dasselbe Fenster, sonst täuschte das Fenster eine Wirkung vor. Ist die letzte
Verbesserung aus, kommt das Einzelbild mit Schicht und Fenster zurück. Gilt ebenso für das PET (J).
Entschieden (30.12.2026, Wunsch: der Filter soll sofort wirken): Kanten anheben (C) glättet nicht mehr von selbst; das
Rauschen neben Knochen wird dann mit angehoben, wer das nicht will, nimmt E dazu. Beim Entrauschen erscheint zuerst eine
schnelle Vorschau, gekennzeichnet; die genaue Fassung ersetzt sie mit kurzer Meldung. Fertige Fassungen bleiben beim
Original im Speicher (höchstens 1,6 GB je Volumen).
Angehoben wird nur an Knochen und Kalk (Übergang 150 bis 250 HU in der direkten Nachbarschaft, eigene Festlegung): Haut,
Pleura und Luftwege bekämen sonst einen hellen Saum, der wie ein Befund aussieht. Wie kräftig es wirkt, bestimmt die
Grenze fürs Überschwingen: nach oben bis 200 HU, nach unten neben Weichteil bis 100 HU, sonst entstünde im
Weichteilfenster eine schwarze Linie um den Knochen (Wunsch vom 30.12.2026: kräftiger). Das Lungenfenster gewinnt dadurch
nichts. Bei feinen Voxeln vergleicht die Rauschminderung mit Lücken, damit dünne Schichten nicht viel länger dauern. Im Bild steht
immer, was verändert ist; Messwerte kommen aus dem Original. Gerechnet wird einmal je Volumen im Hintergrund.
**PET-Rauschen mindern** (`src/petrauschen.rs`, Entscheidung vom 30.12.2026: als Schalter, ab Werk aus): nicht-lokale Mittel
in 3D, leicht (J) und stark (Umschalt+J), nur mit SUV, unabhängig von den CT-Schaltern. Gilt in den drei Ebenen, den Feldern
und der Überlagerung und steht dort im Bild; MIP, Einzelbild und alle Messwerte bleiben Original. Gerechnet wird in SUV, damit
eine Bettgrenze nicht verschmiert. Zuerst erscheint eine einfach geglättete Vorschau mit demselben Schutz der Herde. Kleine Anreicherungen bleiben unverändert, wenn sie die Rauschspitzen ihrer Umgebung überragen; ein
Schutz allein nach der Streuung ließ am echten Fall Rauschspitzen wie Herde stehen. Zahlen am Phantom: Test `tabelle`.
Schwache Herde unter etwa 10 mm verlieren an Höhe, bei starkem Rauschen auch größere. Vergleichsprogramm:
`examples/verbesserung.rs`. Offen: ärztliche Beurteilung, weitere Tracer und Geräte.
Der Schutz der Herde wirkt am Phantom, an einer echten verrauschten Aufnahme aber praktisch nicht: Auch kleine Spitzen über
dem Fünffachen der Umgebung verlieren dort in der Anzeige etwa ein Fünftel (leicht) bis gut ein Drittel (stark). Ob Herd oder
Rauschen, sagt die Messung nicht; offen ist ein Schutz, der echte Herde erkennt, ohne Rauschspitzen stehen zu lassen.
Kleine Aussparungen (kalte Herde) sind nicht geschützt und nicht vermessen; der Hinweis im Bild nennt sie. Höchstens 512 MB je
Volumen und 1 bis 10 mm Punktabstand, sonst abgelehnt: Die Rechnung braucht zeitweise das Fünffache zusätzlich.
Die drei Ebenen zeigen CT mit 3 mm Dicke und bis 1,5 mm Schritt in ganzen Schichten (Mittelwert), einstellbar; PET bleibt dünn. Offen: Stärke je
Fenster, eigene Dicke in den Feldern.

**Kantenanhebung auf Knopfdruck** (Anforderungen dazu). Wunsch: aus Weichteilkernen brauchbare
Knochen- und Lungenbilder herausholen, nur für das Auge.
- Reiner Anzeigefilter: Messwerte, VOI, SUV und Mauswert kommen immer aus den Originalwerten. Ist er an, steht
  „geschärft“ im Bild
- Ein Knopf und eine Taste für An/Aus, Stärke in wenigen Stufen. Vorgabe je Fenster: Knochen und Lunge mit eigener
  Stärke und eigenem Radius, Weichteil aus
- Unscharfmaskierung auf den HU-Werten vor dem Fenstern, nicht auf den 8-Bit-Grauwerten; Radius in mm
- Überschwinger begrenzen (Säume an Knochen und Pleura können Befunde vortäuschen), ebenso die Rauschverstärkung;
  Füllwerte und Bildrand sauber behandeln
- Beim Blättern flüssig, später auch auf MPR-Schichten. Keine herstellereigenen Namen oder Verfahren nachbauen
- Tests: Linienpaar-Phantom mit messbar höherem Kontrast, gleichmäßige Fläche bleibt gleich, Messwerte bleiben bitgleich

Danach:
Zuerst:
1. (fertig, `src/messen.rs`) Flächen messen (Ellipse, Rechteck): Mittelwert, Standardabweichung, Minimum, Maximum, Fläche.
   Es zählen Bildpunkte, deren Mitte darin liegt, ohne Füllwerte; Standardabweichung der Stichprobe (n − 1); PET in SUV
2. (fertig) Winkel messen, bei länglichen Bildpunkten nach den wahren Abständen
3. (fertig, `src/drehung.rs`) Drehen in Vierteln und Spiegeln im Einzelbild; Seitenangaben und Messungen gehen mit, im
   Bild gekennzeichnet. Offen: in Feldern und den drei Ebenen
4. (fertig) Film: Serie oder Mehrbilddatei abspielen (X), Tempo einstellbar; offen: Tempo aus der Datei
5. (fertig, `src/dateifelder.rs`) Alle DICOM-Felder eines Bildes anzeigen, mit Suche (Strg+I)

Danach:
- Messen: Kreis, offenes und geschlossenes Polygon, Cobb-Winkel, Abweichung, Verhältnis, Volumen aus
  Ellipsoid oder Kugel, Pfeil und Freihand
- Maßstab: Strecke von Hand kalibrieren, kalibrierte Ultraschallregionen, Vergrößerungsfaktor bei Röntgen
- Darstellung: eigene Fenstervorgaben und genaue Eingabe, Schärfen und Glätten (im Bild gekennzeichnet),
  Overlays, Vollbild, Sortierung der Serie wählbar
- Bedienung: anpassbare Tasten, Touch-Gesten

### Schritt 7: Import
Zusätzlich zum Abschnitt „Import und Senden“: ZIP auch mit Kennwort.

### Schritt 8: Vergleichen
Baut auf den gekoppelten Feldern aus 5a auf; hier nur, was darüber hinausgeht: verschiedene Studien und Verlauf.
- Serien gleicher Ebene automatisch koppeln, verschiedene Studien von Hand
- 3D-Cursor, mehrere Fenster, mehrere Serien in einem Feld hintereinander
- Voraufnahmen in Hängeprotokollen (aktuell gegen vorher), immer mit Datum gekennzeichnet, damit alt und neu nicht
  verwechselt werden
- PET im Verlauf: warnen, wenn sich Gerät, Rekonstruktion, Filter, Voxelgröße, Zeit pro Bett oder Zeit seit Injektion
  geändert hat

### Schritt 9: Ausgeben
- PNG, JPEG, Film, Zwischenablage, Drucken, DICOM-Export
- PET-MIP als fensterbare DICOM-Serie mit Messwerten und Einheit, als DERIVED gekennzeichnet, nicht als Secondary Capture.
  Vor dem Bau im Standard prüfen, welche Objektart passt
- Anonymisieren nach PS3.15; Gesichter und eingebrannte Texte gesondert beachten, denn das Ändern der Kopfdaten entfernt sie nicht

### Schritt 10: 3D und Spezielles
- Volumendarstellung mit Schnittwerkzeug, STL-Export
- Zeit-Intensitäts-Kurven, DSA mit Maske und Pixelverschiebung, Tomosynthese

### Später entscheiden
- Eigenes lokales Archiv mit Schlagwörtern (widerspricht bisher „keine eigene Datenbank“)
- Viewer zum Mitbrennen auf CD, Aufruf über ein URL-Schema, viele maschinell übersetzte Sprachen
- Webserver zum Teilen von Studien, Druck auf DICOM-Druckern (aus dem Umfang von OsiriX und Horos)

## Messhilfen
Vom Nutzer gewünscht („die ganzen hilfen gehören glaube ich rein“; „Nierenfunktion, Schilddrüse und MIBI nach vorne
ziehen“). Anregung für den Umfang: SekhmetX und LIFEx. Die Stufen ändern die Reihenfolge der Schritte 1 bis 10 nicht.

**Entwurfsregel: Auswertungen nie fest an Tracer oder Organ binden** („nuk ist flexibel“)
- Freie Bausteine, die mit jedem Tracer gehen: ROI/VOI mit wählbarem Untergrund, Verhältnis zweier Regionen
  (Herd/Untergrund, links/rechts), Zeit-Aktivitäts-Kurve, geometrisches Mittel anterior/posterior, Zerfallskorrektur
  mit dem Nuklid aus der Datei, Washout zwischen zwei Zeitpunkten, Ausrichten und Subtrahieren
- Nierenfunktion, Schilddrüse, MIBI usw. sind Vorlagen: Sie belegen Bausteine vor und prüfen eigene Voraussetzungen
- Eine freie Auswertung ohne Vorlage ist immer möglich; sie zeigt nur Messwerte, keine Referenzbereiche

**Stufe A, mit dem Zwischenziel PET/CT**
- Mehrere Herde beschriften, einzeln an- und abwählen (physiologische Aufnahme ausschließen)
- Gesamt-MTV und TLG, beide auch je kg; Dmax (größter Abstand zweier Herde); Ausgabe als CSV
- Pinsel und Repulsor (Schiebekreis) für VOI; ROI und VOI spiegeln und kopieren

**Stufe B1, Grundlage Nuklearmedizin**
- Planare und dynamische NM-Dateien richtig lesen: Mehrbilddateien, Zuordnung über Frame Increment Pointer und
  Energie-, Detektor-, Phasen- und Zeitvektoren, Bilddauer je Phase
- Zählraten statt Rohzählungen, ROI mit Untergrund, Zeit-Aktivitäts-Kurve, geometrisches Mittel aus anterior und posterior
- Planare Ganzkörperaufnahmen (MIBI-Tumorsuche, Skelett, Iod): anterior und posterior nebeneinander, posterior auf
  Wunsch gespiegelt, gemeinsame Fensterung, Herde beschriften, Verhältnis Herd zu Untergrund, Vergleich früh/spät und
  im Verlauf
- SPECT/CT über dieselbe Fusion wie PET/CT

**Stufe B2, Rechner Nuklearmedizin (Reihenfolge fest)**
1. Nierenfunktion: Nephrogramm je Seite, seitengetrennte Funktion mit wählbarem Verfahren (Integral, Patlak-Rutland),
   Tmax, T1/2, Restaktivität, Zeitpunkt der Furosemidgabe
2. Schilddrüse: Uptake (TcTU) mit Spritzenmessung vor und nach Injektion, Paravasat, Zerfallskorrektur und
   Empfindlichkeit der Kamera; ROI für Knoten
3. MIBI Schilddrüse und Nebenschilddrüse. Gemeinsam gebaut: Ausrichtung früh/spät, ROI mit Untergrund,
   zerfallskorrigierter Washout
   - Schilddrüse, hypofunktionelle Knoten: ROI über Knoten, gesundem Gewebe und Untergrund, visueller Vergleich mit dem
     Pertechnetat-Szintigramm, Washout-Index. Formel (Untergrundabzug, Zerfallskorrektur, Vorzeichen), Zeitpunkte und
     Grenzwert aus Leitlinie und Originalarbeit belegen. Unterscheiden sich die Verfahren, ist es wählbar und steht
     neben dem Ergebnis. Keine Aussage zur Dignität
   - Nebenschilddrüse: Verhältnis Herd zu Schilddrüse, Washout, Subtraktion mit Pertechnetat
   - Prüfwerte: künstliche Aufnahmen mit bekanntem Washout, auch ganz ohne: nach Zerfallskorrektur 0 %
4. Danach: Magenentleerung, HIDA, DMSA, Speicheldrüsen

**Stufe B3**
- RECIST und Volumenverdopplungszeit
- Austausch von VOI über DICOM SEG, RTSTRUCT und NIfTI-Masken; Messwerte als DICOM SR
- Stapelverarbeitung; Qualitätskontrolle für NM und PET/CT

**Stufe C, später**
- Radiologie: MRPI, Evans, Körperzusammensetzung L3, Leber PDFF und R2*, Emphysem im CT, Genant, Aorta, Lymphknoten,
  A/N, Mamma-MR, Agatston
- MR: DWI, DTI, DSC, Tofts. PET: Kompartmentanalyse
- Radiomics nur nach IBSI, und nur wenn die öffentlichen IBSI-Referenzwerte getroffen werden
- BI-RADS, LI-RADS, TI-RADS: zuerst Nutzungsbedingungen des ACR klären
- Film-Editor, PDF in DICOM

**Nach Stufe C, eigenes Paket: Myokardszintigrafie**
- Polarplot, EKG-getriggerte Auswertung, Belastung und Ruhe im Vergleich; noch nicht ausgearbeitet

**Regeln für jeden Rechner**
- Eigenes Modul, erst bei Nutzung geladen
- Formel und Grenzwerte aus Originalarbeit oder Leitlinie (EANM, SNMMI, DGN) belegen, Quelle im Kommentar, nichts aus
  dem Gedächtnis
- Voraussetzungen prüfen, sonst mit Begründung ablehnen
- Unabhängig berechnete Prüfwerte; bei NM künstliche Dynamiken mit bekannter Seitenverteilung
- Neben dem Ergebnis stehen Formel, Eingangswerte und Quelle. Nur Messwert und Referenzbereich, keine Diagnose
- SekhmetX (LGPL-3.0-or-later) darf Vorlage sein, aber nie ungeprüft: SUVpeak, MTV und TLG weichen dort vom üblichen
  Vorgehen ab, und je Rechner gibt es nur wenige Tests
- LIFEx (<https://www.lifexsoft.org/>) ist kostenlos, aber nicht quelloffen: nur Funktionen als Anregung, kein Code, keine
  Texte oder Bilder, nichts herunterladen

## EARL-Harmonisierung (nach Überlagerung und MIP)
Ziel: SUV verschiedener Geräte vergleichbar machen. Nie „EARL-konform“ schreiben, die Akkreditierung vergibt nur EARL.

1. **Phantomauswertung:** NEMA-IQ-Phantom, Kugeln 10, 13, 17, 22, 28 und 37 mm finden oder setzen. Recovery für SUVmax,
   SUVmean (50-%-Kontur, Definition nachlesen) und SUVpeak gegen die gewählten EARL-Grenzen, dazu die Kalibrierung im
   Hintergrund. Passenden Gauß-Filter vorschlagen
2. **Harmonisierte Ansicht:** Gauß-Filter in mm FWHM, in 3D, auf den linearen Messwerten nach dem SUV-Faktor je Schicht;
   NaN und Rand sauber behandeln
   - Filter je Gerät, Rekonstruktion und Nuklid mit Datum des Phantoms speichern; bei nicht passender Serie nie still
     anwenden
   - Das Original bleibt Standard. Der harmonisierte SUV steht zusätzlich da, gekennzeichnet („auf EARL2 gefiltert,
     Phantom vom …“), MTV und TLG dazu ebenso
   - Nur glätten, nie schärfen (kein EARL1 → EARL2). Der Anzeigefilter „geschärft“ spielt nie hinein

Vor dem Bau an der Quelle klären, nichts aus dem Gedächtnis eintragen: genaue EARL1- und EARL2-Grenzen je Kugel und Maß
direkt von EARL; eigene Grenzen für Ga-68 und andere Nuklide; echte Phantomdaten (Nutzer ist gefragt).
Grundlage (noch zu lesen): Filter EARL2 → EARL1, je System zu bestimmen <https://pmc.ncbi.nlm.nih.gov/articles/PMC6933045/>;
Ga-68 <https://www.ncbi.nlm.nih.gov/pmc/articles/PMC6841905/> und
<https://link.springer.com/article/10.1186/s40658-021-00400-8>

Tests (künstlich): Punktquelle bekommt die eingestellte FWHM auch bei nicht würfelförmigen Voxeln; Gesamtaktivität bleibt
erhalten; gleichmäßige Fläche unverändert; Kugelphantom mit bekannter Unschärfe ergibt die berechnete Recovery;
Originalwerte bleiben bitgleich.

## Import und Senden (Schritt 7)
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
   (JPEG, JPEG-LS, JPEG 2000, HTJ2K, JPEG XL, RLE), Videos, auch seltene Zeichensätze
2. **Alle Bildarten:** CT, MR, PET, NM (planar, dynamisch, SPECT), Röntgen, Mammographie, Ultraschall, Angiographie,
   Enhanced-/Multiframe-Objekte
3. **Zusatzobjekte ansehen:** Segmentierungen, Strukturen und Dosis aus der Strahlentherapie, Presentation States,
   strukturierte Berichte, eingebettete PDFs, Registrierungen
4. **Später zu entscheiden:** EKG und andere Kurven, digitale Pathologie

Nicht vorgesehen, weil Aufgabe von PACS oder Gerät: Arbeitslisten bereitstellen. Archivbetrieb und Drucken über DICOM sind
seit dem Wunsch nach dem Umfang von OsiriX wieder offen (siehe unten).

### Funktionsumfang von OsiriX und Horos
Wunsch: Auf lange Sicht kann Temnora, was diese beiden können. Die Reihenfolge der Schritte bleibt, Volumen, SUV und VOI
zuerst. Belegt am 29.12.2026 mit:
- **O:** Produktseiten von OsiriX MD (<https://www.osirix-viewer.com/osirix/osirix-md/>, <https://www.osirix-viewer.com/osirix/overview/>)
- **H:** Quellcode von Horos (<https://github.com/horosproject/horos>, Stand `29fb927`): Datei- und Bezeichnernamen, die Funktionen
  wurden nicht ausprobiert. Die Webseite horosproject.org war nicht erreichbar.

Stufe **A** braucht die Nuklearmedizin täglich, **B** regelmäßig, **C** selten. Stufen und Schritte sind ein Vorschlag.

| Stufe | Funktion | Quelle | In Temnora |
|---|---|---|---|
| A | 2D-Ansicht, Fenster, Zoom, Strecken | O, H | vorhanden |
| A | PACS suchen und laden, nur lesend | O, H | vorhanden über DICOMweb; klassisches DICOM geplant (2) |
| A | SUV | H | geplant (3) |
| A | ROI (Fläche, Polygon, Winkel), Kugel | O, H | geplant (3, 6) |
| A | PET/CT- und SPECT/CT-Fusion, MIP | O, H | geplant (5) |
| A | MPR, dicke Schichten | O, H | geplant (4) |
| A | Hängeprotokolle, mehrere Bildschirme | O, H | geplant (5c, Voraufnahmen 8) |
| A | Schlüsselbilder markieren (Key Objects) | O, H | **neu** (6), ans PACS erst mit Schritt 7 |
| A | Messungen speichern und wieder laden | O | **neu** (6) |
| A | Dynamische und 4D-Serien: Zeitachse, Film | O, H | Film (6) und Zeitkurven (10) geplant, Zeitachse **neu** (6) |
| B | Region Growing und Pinsel zum Abgrenzen | O, H | **neu** (nach 3) |
| B | Serien aufeinander ausrichten (Registrierung), zunächst starr über Punktpaare | H | **neu** (5), Ergebnis immer gekennzeichnet |
| B | Import (CD, USB, Ordner), Senden und Empfangen | O, H | geplant (2, 7) |
| B | Anonymisieren | H | geplant (9) |
| B | Export als Bild, Film, DICOM; Druck auf Papier | O, H | geplant (9) |
| B | Befundbericht: Vorlage mit Messwerten und Schlüsselbildern | O (Plugin), H | **neu** (9) |
| B | Filter (Schärfen, Glätten) | O | geplant (6) |
| B | Histogramm, Linienprofil, Lupe | H | **neu** (6) |
| C | Gekrümmte MPR entlang eines Pfads | O, H | **neu** (4) |
| C | Volumendarstellung mit Schnittwerkzeug, STL | O, H | geplant (10) |
| C | Oberflächendarstellung, Knochen entfernen | O, H | **neu** (10) |
| C | Virtuelle Endoskopie mit Kameraflug | O (nur Bildtitel), H | **neu** (10) |
| C | Subtraktion (DSA) | H | geplant (10) |
| C | Kalziumscore | H | **neu** (10) |
| C | Stereodarstellung | H | **neu** (10), Bedarf fraglich |
| C | Andere Bildformate einlesen (TIFF, PNG, JPEG, PDF, ANALYZE, Mikroskopie) | O | PDF im Fernziel, Rest **neu** (7) |
| C | DICOM-Felder bearbeiten | O | beim Import geplant (7), sonst **neu** (7), nur an Kopien |
| C | Automatisch weiterleiten (Autorouting) | H | **neu** (7) |
| C | Erweiterungen (Plugins) | O, H | **neu** (nach 10) |
| C | CD brennen mit Viewer | O, H | „Später entscheiden“ |
| C | Lokale Datenbank mit Alben | O, Alben nur H | „Später entscheiden“ |
| C | Webserver zum Teilen von Studien | O, H | **neu**, „Später entscheiden“ |
| C | Druck auf DICOM-Druckern | O, H | **neu**, „Später entscheiden“ |

**Noch offen, weil es früheren Festlegungen widerspricht:** Lokale Datenbank („keine eigene Datenbank“), Webserver
(Archivbetrieb) und DICOM-Druck waren bisher nicht vorgesehen. Der Wunsch nach vollem Umfang schließt sie ein; gebaut
werden sie erst nach ausdrücklicher Entscheidung.

**Schlank bleiben:** 3D-Darstellung, Datenbank, Erweiterungen und andere große Teile werden erst geladen, wenn man sie
benutzt. Startzeit und Speicher ohne diese Teile vor und nach dem Einbau messen.

**Rechte:** OsiriX MD ist geschlossen: nur Funktionen als Anregung, kein Code, keine Symbole, keine Namen. Horos steht laut
`LICENSE` unter LGPL-3.0, der Text selbst nennt aber unvollständige Dateiköpfe und eine frühere GPL-Zeit. Deshalb Code nur
nach Prüfung der jeweiligen Datei und mit Quellenangabe. Die Namen Horos und OsiriX werden nicht zur Werbung benutzt.

## Regeln
- Testbilder sind künstlich (`src/testdaten.rs`) oder öffentlich und anonymisiert. Nie echte Patientendaten ins Repo.
- Alles, was Werte, Längen oder Seiten betrifft, braucht einen Test mit bekanntem Ergebnis.
- Was nicht sicher richtig dargestellt werden kann, wird mit einer Meldung abgelehnt, nicht geraten.
- Dateien und Antworten vom PACS gelten als nicht vertrauenswürdig (Vorschlag): Größen prüfen, kaputte Dateien und
  JPEG-Daten automatisiert testen. Anlass: RadiAnt 2026.1 behob einen Absturz durch manipulierte JPEG-Daten
  (CVE-2026-17264, laut Versionsseite des Herstellers).
- Betriebssystemoffen (Linux, Windows, macOS), Linux/GNOME zuerst: keine Linux-Eigenheiten im Code (Pfade nur über `Path`, kein D-Bus,
  keine festen Verzeichnisse); neue Abhängigkeiten nur, wenn es sie für alle drei gibt. Was unvermeidbar
  systemabhängig ist, kommt in eine eigene Datei mit `cfg`.
- Messwerte: siehe „Pflichttests“. Ohne diese Tests geht keine Messfunktion und kein SUV in Betrieb.
- Schritt 3: SUV gegen einen unabhängigen Betrachter prüfen (Zerfallskorrektur, Einheit, Injektionszeit).
- SUV bei Decay Correction NONE: Die Dosis zerfällt bis zu Acquisition Date/Time des einzelnen Bildes, nicht bis zur
  Series Time. Mittelung über die Actual Frame Duration t: (1 − exp(−λt)) / (λt).
- Bei NONE hat jede Bettposition einen eigenen Faktor. Vor jeder VOI, MIP oder Volumenrechnung alle Schichten auf einen
  Stand bringen; die gespeicherten Bq/ml bleiben dabei unverändert.
- Fehlt einer Schicht der Faktor, hat das ganze Volumen keinen SUV. Die Einheit ist dann Bq/ml, nie „SUV“.
- Kein SUV bei fehlender Halbwertszeit oder Zeit, unklarem UTC-Versatz oder NONE in Mehrbilddateien ohne eigene Zeiten.

## Pflichttests
Das erwartete Ergebnis wird unabhängig berechnet, nie mit der eigenen Formel.

**SUV, VOI und PET (Schritt 3; Nr. 9 erst in Schritt 5)**

Stand: 1 bis 8 und 14 bis 20 geprüft, jeweils in `tests/suv.rs`, `tests/voi.rs` oder `tests/volumen.rs`.

1. Decay Correction START, ADMIN und NONE getrennt. NONE darf nicht mit der vollen Injektionsdosis rechnen
   (F-18, 60 min: sonst rund 32 % zu niedrig)
2. Nachbearbeitete Serie, deren Series Time nach der Acquisition Time liegt: richtiger Bezugszeitpunkt oder Ablehnung
   (30 min: sonst rund 21 % zu hoch)
3. Datum und Uhrzeit immer aus derselben Ebene; Zeitzone; Injektion vor Mitternacht; unplausibel langer Abstand
   wird abgelehnt
4. Fehlt Gewicht, Dosis, Halbwertszeit oder Zeit: kein SUV, mit Begründung
5. Units BQML, CNTS (Philips-Faktor nur bei passendem Private Creator) und GML
6. Umrechnungsfaktor je Schicht, auch im Volumen
7. SUVpeak: höchstes Mittel einer 1-cm³-Kugel suchen, nicht nur am SUVmax; bekanntes Phantom
8. MTV und TLG nur für die gewählte Läsion, 41 % bezogen auf deren Maximum; ohne SUV steht nirgends „SUV“
9. Fusion nur bei gleicher Frame of Reference, sonst Warnung; keine automatische Streckung

Prüfwerte zu 1 und 3: 370 MBq F-18 (Halbwertszeit 6586,2 s), 70 kg, SUV 1. Auf die Injektion bezogen
5285,71 Bq/ml, nach 60 min 3618,77, nach 80 min 3189,4 (Zeitpunktwerte ohne Mittelung über die Aufnahmedauer).

Weitere (Nummern 10 bis 13 stehen unter „Allgemein“):

14. NONE mit zwei Betten zu verschiedenen Zeiten: Eine VOI über beide ergibt SUVmean 1,0
15. NONE mit langer Aufnahmedauer: Mittelung über die Actual Frame Duration
16. Einer Schicht fehlt der Faktor: ganzes Volumen in Bq/ml, kein „SUV“
17. Unklarer UTC-Versatz, NONE in Mehrbilddatei ohne eigene Zeiten: kein SUV, mit Begründung
18. Kugelvolumen gegen 4/3·π·r³, auch bei nicht kubischen Voxeln
19. Isokontur und feste Schwelle an einer künstlichen Läsion; nichts außerhalb der Kugel zählt mit
20. Volumen: fehlende, doppelte, ungleich entfernte oder verkippte Schicht wird abgelehnt. Fehlt die erste
    oder letzte Schicht, ist das nicht erkennbar

**Allgemein**

| Nr. | Regel | Stand |
|---|---|---|
| 10 | VOI-Tabellen verändern nur die Anzeige, nie Messwerte | geprüft (`kontrasttabelle_gilt_bis_zum_eigenen_fenster`) |
| 11 | Füllwerte (Pixel Padding) zählen nicht in Mittelwert und Minimum | geprüft im Volumen, auch Pixel Padding Range Limit und in der VOI (`fuellwerte_zaehlen_nicht`); für die Flächenmessung dort erneut prüfen |
| 12 | Pixelabstand nie ersetzen oder schätzen, auch bei sehr länglichen Pixeln oder unter 0,1 mm | geprüft (`laengliche_und_sehr_kleine_punkte`) |
| 13 | „HU“ nur mit Rescale und passendem Rescale Type | geprüft (`einheiten_nur_mit_grundlage`) |

**Gleiche Ergebnisse überall:** SUV, VOI und MPR mit einem und mit mehreren Fäden bitgleich. Zwischen Prozessorarten gilt
eine vorher festgelegte Toleranz. Ausgaben und Berichte nennen später Version und Build.

## Fremde Bausteine
Temnora bleibt eigenständig. Aus SekhmetX (<https://github.com/CosmicTaco22/SekhmetX>, Rust, LGPL-3.0-or-later,
geprüft wurde 0.9.50) kommen nur einzelne Teile in Frage, denn die Messkette dort ist nicht verlässlich:
- `src/geometry/orientation.rs`: Seitenangaben beim Drehen und Spiegeln (Schritt 6)
- `SliceRegularity` aus `src/volume.rs`: fehlende oder ungleiche Schichten erkennen (Schritt 3)

Vorher prüfen, ob Selberschreiben nicht kürzer ist. Wenn übernommen: Urheber und Herkunft nennen (auch IsiX und
Horos), Lizenztext LGPL-3 beilegen, eigene Tests schreiben.
Immer selbst schreiben: SUV, SUVpeak, MTV/TLG, Fusion.

## Aufbau
- `modell.rs` Dateien lesen, Serien bilden, sortieren (nur Kopfdaten)
- `geometrie.rs` Lage im Patienten, Seitenangaben
- `bild.rs` Bildpunkte, Messwerte, Fensterung, Strecken
- `datenstrom.rs` Kopfdaten komprimierter Bilder gegen die DICOM-Felder prüfen
- `tabelle.rs` Umrechnungs- und Kontrasttabellen, Farbpaletten
- `volumen.rs` Schichten zu einem geprüften Volumen zusammensetzen
- `suv.rs` Faktor von Messwert zu SUVbw je Bild, `voi.rs` Messen in der Kugel
- `eigene.rs` eigene Angaben und Nuklidtabelle, `angaben.rs` der Dialog dazu
- `zahlen.rs` Zahlen lesen und schreiben nach Ländereinstellung, für alle Eingaben
- `mpr.rs` Schnitte in beliebiger Lage und Dicke durch ein Volumen, Ergebnis sind Messwerte; `mpransicht.rs` die drei Ebenen
- `lader.rs` Vorausladen in Arbeitsfäden, Speicher begrenzt auf 1,5 GB
- `dicomweb.rs` Suchen und Laden aus dem PACS (nur lesend), `pacs.rs` der Dialog dazu
- `zwischenspeicher.rs` Bilder aus dem PACS, beim Schließen gelöscht
- `gegenstelle.rs` nachgebauter Server, nur für Tests
- `ansicht.rs` Bildfläche, `ansicht/kugeln.rs` Messkugeln darin, `hauptfenster.rs` Fenster, Liste, Aktionen

## Stand PACS
- Fertig: Studie nach Name, Patienten-ID oder Datum suchen, ganze Studie laden und anzeigen, nur lesend
- **Offen: Test mit einem echten Orthanc.** Bisher lief alles nur gegen die eigene nachgebaute Gegenstelle auf
  localhost. Die prüft das Verhalten von Temnora, nicht das eines echten PACS, und ersetzt diesen Test nicht.
- Offen: Kennwort im Schlüsselbund (bisher jedes Mal eingeben), mehrere Server, Proxy (wird bisher bewusst ignoriert), einzelne Serien laden,
  Bilder schon während des Ladens zeigen, C-FIND/C-MOVE für PACS ohne DICOMweb

## Bedienungstest
`cargo build --examples`, dann `tests/bedienung.sh`: echte Maus- und Tastaturereignisse in einer unsichtbaren,
abgeschotteten GNOME-Sitzung (braucht `mutter` und `dbus-run-session`). Nur Linux.

## Windows
Wird bei jedem Hochladen auf GitHub gebaut und getestet. Die Oberfläche hat dort noch niemand geprüft. GTK4 und libadwaita gibt es dort über MSYS2 oder gvsbuild.
Vorbereitet (nur unter Linux geprüft): kein Konsolenfenster (`main.rs`), alle Symbole eingebettet (`tests/symbole.rs`). Offen:
- Start und Bedienung unter Windows
- Paket mit allen GTK-Bibliotheken, App-Symbol und Dateizuordnung für `.dcm`
- Pfade mit Umlauten, Netzlaufwerke und lange Pfade prüfen

## Vor der Veröffentlichung
- Name „Temnora“ (bis 30.12.2026 „Tomela“; geändert wegen der EU-Marke NOMELA für Software und Medizin und weil „tómela“
  auf Spanisch „nehmen Sie sie“ heißt): In TMview unter den ersten 30 von 67 ähnlichen Einträgen in den Klassen 9, 10, 42
  und 44 kein gleicher Name, ähnlich sind Tenora, Tempora und Temora. Vor einem Verkauf anwaltlich prüfen lassen
- Vorschlag: Lizenzen aller verwendeten Pakete automatisch auf Verträglichkeit mit der AGPL prüfen

### Reproduzierbare Builds
Pflicht vor der ersten Veröffentlichung. Einen ersten Vergleich früher machen, solange Abweichungen leicht zu finden
sind. Schon da: `Cargo.lock` im Repo (alles von crates.io mit Prüfsummen), Commit-Datum statt Bauzeit, Bau ohne Git.
1. Rust-Version festlegen: `rust-toolchain.toml` und `rust-version` in `Cargo.toml`; bisher baut das jeweils aktuelle
   Arch-Paket. Nur mit `--locked` bauen
2. Pfade ersetzen: `--remap-path-prefix` für Projekt, Cargo-Registry und Rust-Quellen; für die C- und C++-Teile (cmake)
   `-ffile-prefix-map` und `SOURCE_DATE_EPOCH` aus dem Commit
3. Feste Umgebung für veröffentlichte Pakete, denn GTK, libadwaita, C++-Compiler und cmake gehören dazu. Linux:
   Flatpak mit fester Laufzeitversion oder Container mit festem Digest. Windows und macOS getrennt; Signaturen beim
   Vergleich herausnehmen
4. gresource und Archive ohne Zeitstempel und in fester Reihenfolge
5. Veröffentlicht wird nur aus einem sauberen, markierten Commit, nie mit „+“ am Build. Dazu SHA-256, Liste der
   Bestandteile (SBOM, z. B. CycloneDX) und Prüfung auf bekannte Lücken und Lizenzen (cargo-audit, cargo-deny)
6. Test: zweimal aus demselben Commit bauen, mit anderem Ordner, HOME, anderer Zeitzone, Ländereinstellung und Zahl der
   Jobs. SHA-256 vergleichen, bei Abweichung diffoscope. Erst wenn beide gleich sind, „reproduzierbar“ schreiben. Auf
   dem jetzigen PC nur nacheinander und gebremst

Davon getrennt sind **reproduzierbare Rechenergebnisse**, siehe „Pflichttests“.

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
