# PACS

Temnora searches and loads studies over DICOMweb (QIDO-RS and WADO-RS). It only reads; it cannot change or delete anything.

- Search by name, patient ID or date, then load the whole study
- Certificates are checked by the operating system
- The password is asked for each time and not stored

So far this was tested only against a simulated server, **not against a real PACS** such as Orthanc.

**Not there yet:** classic DICOM (C-FIND, C-MOVE), sending, single series, several servers.
