meta:
  id: ft3185_rt
  title: RT Systems FT-3185 Programmer .FT3185 document (raw struct dump)
  file-extension: FT3185
  endian: le
  imports:
    - ft3185_image
doc: |
  An RT Systems FT-3185 Programmer .FT3185 file is a raw dump of the program's StdSystemData structure, little
  endian, packed, with no magic number, compression or file checksum beyond the header's: a 94-byte header, 200
  memory, 20 limit, 1 VFO and 1 HOME document records of 295 bytes (the same record as the FTX-1 document, with the
  receive DCS code at byte 75), the common data (82 bytes), ten DTMF memories of 33 bytes, the RadioSpecific
  structure (1,752 bytes), a 9-byte image-state marker and the embedded radio image (format ft3185_image). There
  is one layout, 74,113 bytes. Detection is by content, never by the extension: the size, the header size byte 94,
  the name prefix "Yaesu FT-3185", the header checksum, a file version of at most 5 and an image-state marker of
  READIMAGE, NEWIMAGE- or OLDIMAGE- at offset 67,748 (spec/dictionary/normalisation.json, rule ft3185_rt_layout_detection).
  Field meaning, units and enums are in spec/dictionary/fields.json and enums.json; the rules that turn a document
  record into the radio document are not byte layout and live in the dictionary.
seq:
  - id: header
    type: header
    size: 94
    doc: "RT file header."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: memory
    type: document_record
    repeat: expr
    repeat-expr: 200
    doc: "Memory channels 0 to 199 (slot 0 to 199)."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: limit
    type: document_record
    repeat: expr
    repeat-expr: 20
    doc: "Ten scan limit pairs, 20 records (slot 200 to 219: L0, U0 to L9, U9)."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: vfo
    type: document_record
    repeat: expr
    repeat-expr: 1
    doc: "The VFO record; the file stores it before the HOME record."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: home
    type: document_record
    repeat: expr
    repeat-expr: 1
    doc: "The HOME channel (the 2 m band is the only HOME of this radio)."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: common
    type: common
    size: 82
    doc: "Common data: dates, versions and unused flags (the same 82-byte structure as the FTX-1 document)."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: dtmf
    type: dtmf_memory
    repeat: expr
    repeat-expr: 10
    doc: "Ten DTMF memories of 33 bytes: the settings dialog of the program edits them; the radio image keeps them as 16-byte memories."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: radio_specific
    type: radio_specific
    size: 1752
    doc: "RadioSpecific structure (1,752 bytes): the five PMG special memories, ARTS and busy-lockout flags, the program's copy of the set-mode block, the stale PMG image copy and the weather-channel names."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: image_state
    type: image_state
    size: 9
    doc: "Image-state marker in front of the embedded radio image."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: image
    type: ft3185_image
    size: 6356
    doc: "The radio image, embedded verbatim (format ft3185_image)."
    -evidence: C
    -source: [vendor-program, vendor-file]
types:
  header:
    meta:
      endian: le
    doc: "The 94-byte StdHeader at the start of the file."
    seq:
    - id: header_size
      type: u1
      valid: 94
      doc: "Size of this header, 94; the first byte of the file (an ASCII caret)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: radio_name
      size: 20
      doc: "\"Yaesu FT-3185\", zero padded; the program accepts any name that starts with it."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: guid
      size: 16
      doc: "Sixteen bytes the program neither writes nor reads; zero in every file seen. Exported as lower-case hex."
      -evidence: E
      -source: [vendor-file]
    - id: file_version
      type: u1
      valid: {"max": 5}
      doc: "File structure version, 5; the program refuses a larger value."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: radio_number
      size: 10
      doc: "\"AH087N\", zero padded: the model code of the radio image."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: memory_offset
      type: u4le
      doc: "File offset of the memory channels (94)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: memory_count
      type: u4le
      doc: "Number of memory channels (200)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: memory_groups
      type: u1
      doc: "Number of memory groups (1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: limit_offset
      type: u4le
      doc: "File offset of the limit (PMS) channels (59,094)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: limit_count
      type: u4le
      doc: "Number of limit channels (20)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: limit_groups
      type: u1
      doc: "Number of limit groups (1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: home_offset
      type: u4le
      doc: "File offset of the HOME channel (65,289)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: home_count
      type: u4le
      doc: "Number of HOME channels (1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: home_groups
      type: u1
      doc: "Number of HOME groups (1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vfo_offset
      type: u4le
      doc: "File offset of the VFO record (64,994); the VFO record is stored before the HOME record."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vfo_count
      type: u4le
      doc: "Number of VFO records per group (1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vfo_groups
      type: u1
      doc: "Number of VFO groups (1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dtmf_offset
      type: u4le
      doc: "File offset of the DTMF section (65,666)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dtmf_groups
      type: u1
      doc: "Number of DTMF memories (10)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: radio_specific_offset
      type: u4le
      doc: "File offset of the RadioSpecific structure (65,996)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: checksum
      type: u1
      doc: "Sum of bytes 0 to 92 modulo 256; the program verifies it on opening and recomputes it on saving, so a document never carries it."
      -evidence: C
      -source: [vendor-program, vendor-file]
  common:
    meta:
      endian: le
    doc: "Dates and versions of the document, plus a few flags the program does not use."
    seq:
    - id: new_year_low
      type: u1
      doc: "Low byte of the year when the document was created."
      -evidence: E
      -source: [vendor-file]
    - id: new_month
      type: u1
      doc: "Month when the document was created, counted from 0."
      -evidence: E
      -source: [vendor-file]
    - id: new_day
      type: u1
      doc: "Day of month when the document was created."
      -evidence: E
      -source: [vendor-file]
    - id: new_hour
      type: u1
      doc: "Hour when the document was created."
      -evidence: E
      -source: [vendor-file]
    - id: new_minute
      type: u1
      doc: "Minute when the document was created."
      -evidence: E
      -source: [vendor-file]
    - id: new_version_major
      type: u1
      doc: "Major number of the programmer version at that time; the document value is major.minor.build."
      -evidence: E
      -source: [vendor-file]
    - id: new_version_minor
      type: u1
      doc: "Minor number of the programmer version at that time."
      -evidence: E
      -source: [vendor-file]
    - id: new_version_build
      type: u2le
      doc: "Build number of the programmer version at that time."
      -evidence: E
      -source: [vendor-file]
    - id: read_from_year_low
      type: u1
      doc: "Low byte of the year when the document last received data from a radio."
      -evidence: E
      -source: [vendor-file]
    - id: read_from_month
      type: u1
      doc: "Month when the document last received data from a radio, counted from 0."
      -evidence: E
      -source: [vendor-file]
    - id: read_from_day
      type: u1
      doc: "Day of month when the document last received data from a radio."
      -evidence: E
      -source: [vendor-file]
    - id: read_from_hour
      type: u1
      doc: "Hour when the document last received data from a radio."
      -evidence: E
      -source: [vendor-file]
    - id: read_from_minute
      type: u1
      doc: "Minute when the document last received data from a radio."
      -evidence: E
      -source: [vendor-file]
    - id: read_from_version_major
      type: u1
      doc: "Major number of the programmer version at that time; the document value is major.minor.build."
      -evidence: E
      -source: [vendor-file]
    - id: read_from_version_minor
      type: u1
      doc: "Minor number of the programmer version at that time."
      -evidence: E
      -source: [vendor-file]
    - id: read_from_version_build
      type: u2le
      doc: "Build number of the programmer version at that time."
      -evidence: E
      -source: [vendor-file]
    - id: save_year_low
      type: u1
      doc: "Low byte of the year when the document was last saved."
      -evidence: E
      -source: [vendor-file]
    - id: save_month
      type: u1
      doc: "Month when the document was last saved, counted from 0."
      -evidence: E
      -source: [vendor-file]
    - id: save_day
      type: u1
      doc: "Day of month when the document was last saved."
      -evidence: E
      -source: [vendor-file]
    - id: save_hour
      type: u1
      doc: "Hour when the document was last saved."
      -evidence: E
      -source: [vendor-file]
    - id: save_minute
      type: u1
      doc: "Minute when the document was last saved."
      -evidence: E
      -source: [vendor-file]
    - id: save_version_major
      type: u1
      doc: "Major number of the programmer version at that time; the document value is major.minor.build."
      -evidence: E
      -source: [vendor-file]
    - id: save_version_minor
      type: u1
      doc: "Minor number of the programmer version at that time."
      -evidence: E
      -source: [vendor-file]
    - id: save_version_build
      type: u2le
      doc: "Build number of the programmer version at that time."
      -evidence: E
      -source: [vendor-file]
    - id: send_to_year_low
      type: u1
      doc: "Low byte of the year when the document last sent data to a radio."
      -evidence: E
      -source: [vendor-file]
    - id: send_to_month
      type: u1
      doc: "Month when the document last sent data to a radio, counted from 0."
      -evidence: E
      -source: [vendor-file]
    - id: send_to_day
      type: u1
      doc: "Day of month when the document last sent data to a radio."
      -evidence: E
      -source: [vendor-file]
    - id: send_to_hour
      type: u1
      doc: "Hour when the document last sent data to a radio."
      -evidence: E
      -source: [vendor-file]
    - id: send_to_minute
      type: u1
      doc: "Minute when the document last sent data to a radio."
      -evidence: E
      -source: [vendor-file]
    - id: send_to_version_major
      type: u1
      doc: "Major number of the programmer version at that time; the document value is major.minor.build."
      -evidence: E
      -source: [vendor-file]
    - id: send_to_version_minor
      type: u1
      doc: "Minor number of the programmer version at that time."
      -evidence: E
      -source: [vendor-file]
    - id: send_to_version_build
      type: u2le
      doc: "Build number of the programmer version at that time."
      -evidence: E
      -source: [vendor-file]
    - id: save_use_setting_file
      type: u1
      doc: "Flag of the vendor program; 0 in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: send_use_setting_file
      type: u1
      doc: "Flag of the vendor program; 0 in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: frequency_pairs
      type: u2le
      repeat: expr
      repeat-expr: 20
      doc: "Ten pairs of 16-bit values the program never reads; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: extra
      type: u1
      doc: "Spare byte; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: cpu_type
      type: u2le
      doc: "CPU type word; 0 in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: struct_version
      type: u1
      doc: "Version of the document structure, 6 in files RT writes."
      -evidence: E
      -source: [vendor-file]
  document_record:
    meta:
      endian: le
      bit-endian: le
    doc: "The 295-byte StdMemory record that holds a memory, limit, VFO, HOME or PMG special-memory channel of the document."
    seq:
    - id: used
      type: b1
      doc: "Slot holds a channel (StdMemory Used). The converter writes a channel to the radio image only when it is set; a deleted channel can keep stale data with the flag clear."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mgrp
      type: b1
      doc: "Memory-group flag of the shared record; not used by the FT-3185 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: show_alpha
      type: b1
      doc: "Show the name instead of the frequency (image MemInfo bit 1; HOME info bit 1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: att
      type: b1
      doc: "Attenuator flag of the shared record; not used by the FT-3185 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: tx_inhibit
      type: b1
      doc: "Transmit inhibit; not used by the FT-3185 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: offset_reverse
      type: b1
      doc: "Offset reverse; not used by the FT-3185 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: clock_shift
      type: b1
      doc: "Clock shift; copied to image channel byte 0 bit 3 and back."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_narrow
      type: b1
      doc: "Narrow transmit flag of the shared record; not used by the FT-3185 conversion (narrow travels in the operating mode, 3 FM Narrow)."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rx
      type: u4le
      doc: "Receive frequency in Hz; the radio image holds it as BCD in 10 Hz steps, so a writer truncates to 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx
      type: u4le
      doc: "Transmit frequency in Hz; RX plus or minus the offset for a repeater channel, RX for simplex, independent for split."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: offset
      type: u4le
      doc: "Repeater offset in Hz (600,000 for 2 m repeaters); the converter substitutes the standard offset of the band when it is 0."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: direction
      type: b7
      doc: "Offset direction: 0 simplex, 1 minus, 2 plus, 3 DUP-, 4 DUP+, 5 split (odd), 6 ARS, 7 no transmit. The program offers 0, 1, 2 and 5; the converter writes 1 and 3 as minus, 2 and 4 as plus, 5 as odd and everything else as simplex."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: reverse
      type: b1
      doc: "Reverse flag; not used by the FT-3185 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: mode
      type: b6
      doc: "RT Systems operating mode number; 0 FM and 3 FM Narrow are the only values the program accepts. 3 sets the image narrow bit, every other value clears it."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: half_deviation
      type: b1
      doc: "Half deviation; not used by the FT-3185 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pager_enable
      type: b1
      doc: "Pager enable; not used by the FT-3185 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: name
      size: 30
      doc: "Channel name, up to 15 UTF-16 little-endian characters, zero padded; the program limits it to 6 characters and the radio image holds 6 low bytes."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tone_mode
      type: b5
      doc: "Squelch type: 0 none, 1 tone, 2 T sql, 3 DCS, 8 reverse CTCSS, 9 D code, 10 T DCS, 11 D tone and 14 pager convert to the image tone mode; 4, 5, 6 and 7 (bell, DTCS, DTCS beep, T sql beep) are written as none."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: packet_speed
      type: b3
      doc: "Upper bits of the tone-mode byte; the converter leaves them alone."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: ctcss_enc
      type: u1
      doc: "Index into the 50 CTCSS tones for transmit; copied unchanged to image channel byte 13."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: ctcss_dec
      type: u1
      doc: "Index into the 50 CTCSS tones for receive (12 = 100.0 Hz is the default); copied unchanged to image channel byte 12."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dcs_low
      type: u1
      doc: "DCS code index, low 8 bits (the 104 codes of the radio fit in them); copied unchanged to image channel byte 15."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dcs_polarity
      type: b4
      doc: "DCS polarity; only 3 (both inverted) survives, as the image dcs_invert bit. 0, 1 and 2 are written as not inverted, and an image bit of 1 reads as 3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dcs_high
      type: b2
      doc: "Bits 8 and 9 of the DCS code index; not used by the FT-3185 (the index is below 256)."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dcs_rx_high
      type: b2
      doc: "High bits of the receive DCS code; not used by the FT-3185 (the index is below 256)."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: step
      type: b7
      doc: "Tuning step index of the program: 0 5k, 1 6.25k, 2 9k, 3 10k, 4 12.5k, 5 15k, 6 20k, 7 25k, 8 30k, 9 50k, 10 100k. The conversion to the image step is lossy."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: auto_step
      type: b1
      doc: "Automatic step flag; not converted (the image auto-step bit is always set on write and cleared on HOME)."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: ani
      type: u1
      doc: "ANI code select; not used by the FT-3185 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: skip
      type: u1
      doc: "Scan setting: 0 scan, 1 skip, 2 P scan. The image keeps only the lowest bit, so P scan is written as scan."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_power
      type: b4
      doc: "Transmit power: 0 low, 1 medium, 2 high, 7 turbo; the conversion to the image power nibble maps every other value to turbo."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dtmf
      type: b4
      doc: "DTMF select; not used by the FT-3185 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pager_type
      type: u1
      doc: "Pager type; zero in the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pager_channel
      type: u1
      doc: "Pager channel; zero in the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pager_code
      type: u1
      doc: "Pager code; zero in the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: banks
      size: 3
      doc: "Membership bits of 24 memory banks; zero in the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: channel_index
      type: u2le
      doc: "Channel index word; zero in the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: bank
      type: u4le
      doc: "Bank number; 0xFF in 106 of the 132 used records of the files seen, 0 in the others."
      -evidence: E
      -source: [vendor-file]
    - id: bank_channel_number
      type: u4le
      doc: "Channel number inside the bank; 0xFFFFFFFF in 106 of the 132 used records of the files seen, 0 in the others."
      -evidence: E
      -source: [vendor-file]
    - id: unknown_70
      size: 1
      doc: "Scrambler and repeater-use bits of the shared record; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: icon
      type: b6
      doc: "Icon number; 0 in the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: latlng_position
      type: b2
      doc: "Position flag that the program sets when it imports a latitude; 1 in 110 of 148 used channels of one file and not an icon value."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unknown_72
      size: 3
      doc: "Network and radio-IC flags of the shared record (bytes 72 to 74); zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: rx_dcs_code
      type: u1
      doc: "Receive DCS code index (byte 75 of the shared record); copied unchanged to image channel byte 14."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: ipo
      type: b2
      doc: "Front end: 0 IPO, 1 AMP 1, 2 AMP 2; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_76_0x04
      type: b1
      doc: "Unnamed bit of the radio-specific flag bytes; never set; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-file]
    - id: tuner
      type: b1
      doc: "Built-in tuner on; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: tx_clar
      type: b1
      doc: "TX clarifier on; carried to the radio only as a flag; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rx_clar
      type: b1
      doc: "RX clarifier on; carried to the radio only as a flag; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_76_0xc0
      type: b2
      doc: "Unnamed bits of the radio-specific flag bytes; never set; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-file]
    - id: sdx
      type: b1
      doc: "Super-DX on; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_77_0x02
      type: b1
      doc: "Unnamed bit of the radio-specific flag bytes; never set; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-file]
    - id: dnr
      type: b4
      doc: "Digital noise reduction level, 0 off and 1 to 10; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: digi_nar
      type: b1
      doc: "Narrow filter for the digital modes; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pkt_nar
      type: b1
      doc: "Narrow filter for the packet (DATA) modes; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rtty_nar
      type: b1
      doc: "RTTY narrow filter on; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: cw_nar
      type: b1
      doc: "CW narrow filter on; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: ssb_nar
      type: b1
      doc: "SSB narrow filter on; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_78_0xf8
      type: b5
      doc: "Unnamed bits of the radio-specific flag bytes; never set; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-file]
    - id: nb
      type: b4
      doc: "Noise blanker level, 0 off and 1 to 10; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_79_0xf0
      type: b4
      doc: "High nibble of the noise-blanker byte; never set; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-file]
    - id: dg_id_tx
      type: u1
      doc: "DG-ID for transmit; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dg_id_rx
      type: u1
      doc: "DG-ID for receive; shared-record field that the FT-3185 programmer does not use."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rpt_freq
      type: u4le
      doc: "Four bytes of the shared record that the FT-3185 programmer uses only in the five PMG special memories: bytes 84 and 85 (high byte first) hold the grid row of the channel copied in by \"Add to PMG Group\"; zero elsewhere."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: name_extension
      size: 22
      doc: "Second name of the shared record; never used by the FT-3185 programmer."
      -evidence: E
      -source: [vendor-file]
    - id: tx_step
      type: b6
      doc: "Transmit tuning step index; 4 in 106 of the 132 used records of the files seen, 0 in the others."
      -evidence: E
      -source: [vendor-file]
    - id: unnamed_108_0xc0
      type: b2
      doc: "Latitude and longitude type bits of the shared record; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: latitude
      size: 4
      doc: "Latitude as a float or integer union of the shared record; a float of about 48 in Austrian repeater channels of one file, set only by an import."
      -evidence: E
      -source: [vendor-file]
    - id: longitude
      size: 4
      doc: "Longitude as a float or integer union of the shared record; a float of about 16 in Austrian repeater channels of one file."
      -evidence: E
      -source: [vendor-file]
    - id: utc_offset
      size: 2
      doc: "UTC offset of the shared record; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: tx_operating_mode
      size: 1
      doc: "Transmit operating mode of the shared record; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: extra
      size: 13
      doc: "Spare bytes of the shared record; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: comment
      size: 162
      doc: "Free comment of up to 81 UTF-16 little-endian characters (the Comment column of the program's CSV export)."
      -evidence: E
      -source: [vendor-program, vendor-file]
  dtmf_memory:
    doc: "One DTMF memory of the document (a 33-byte C string)."
    seq:
    - id: text
      size: 33
      doc: "DTMF memory text: ASCII (0-9, A-D, *, #), zero padded; the dialog limits the input to 16 characters. Zero in every file seen."
      -evidence: C
      -source: [vendor-program, vendor-file]
  radio_specific:
    meta:
      endian: le
    doc: "The RadioSpecific structure of the document (1,752 bytes): the base of the rt_copy offsets of menu_ft3185.json."
    seq:
    - id: pmg
      type: document_record
      repeat: expr
      repeat-expr: 5
      doc: "The five PMG special memories (P-1 to P-5) as document records; the image copy has 16-byte records."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: flags
      type: flags
      doc: "ARTS enable and busy-carrier lockout flags."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: set_mode
      size: 112
      doc: "The program's copy of the 112-byte set-mode block of the radio image (layout: ft3185_image); the document copy is the authority for the settings."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: pmg_image
      size: 83
      doc: "Stale copy of the image PMG area: five 16-byte channel records, then auto-scan, count and current bytes (83 bytes)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: wx_names
      type: wx_name
      repeat: expr
      repeat-expr: 10
      doc: "Ten weather-channel names of 8 bytes; no vendor class references them."
      -evidence: C
      -source: [vendor-program]
  flags:
    doc: "The two flag bytes in front of the set-mode copy."
    seq:
    - id: arts_mode
      type: u1
      doc: "ARTS enable (checkbox of the settings dialog), 0 or 1; the image has no ARTS flag (image byte 59 is the operating mode)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: busy_carrier_lockout
      type: u1
      doc: "Busy-carrier lockout; only the document carries it, the dialog never touches it (the menu item BCLO is set-mode byte 28)."
      -evidence: C
      -source: [vendor-program]
  wx_name:
    doc: "One weather-channel name of the document."
    seq:
    - id: name
      size: 8
      doc: "One weather-channel name, 8 bytes; 0xFF is padding and empty."
      -evidence: C
      -source: [vendor-program]
  image_state:
    meta:
      endian: be
    doc: "Nine ASCII bytes in front of the embedded radio image."
    seq:
    - id: marker
      type: str
      encoding: ASCII
      size: 9
      valid: {"any-of": ["\"READIMAGE\"", "\"NEWIMAGE-\"", "\"OLDIMAGE-\""]}
      doc: "READIMAGE when the radio image was read from a radio, NEWIMAGE- for a factory template that never saw a radio, OLDIMAGE- after an import of an older file type."
      -evidence: C
      -source: [vendor-program, vendor-file]
