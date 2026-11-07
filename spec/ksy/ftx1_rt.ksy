meta:
  id: ftx1_rt
  title: RT Systems FTX-1 Programmer .FTX1 document (raw struct dump)
  file-extension: FTX1
  endian: le
  imports:
    - ftx1_image
doc: |
  An RT Systems FTX-1 Programmer .FTX1 file is a raw dump of the program's StdSystemData structure, little
  endian, packed, with no magic number, compression or checksum beyond the header's: a 94-byte header, 999
  memory, 100 limit, 90 VFO and 5 HOME document records of 295 bytes, the common data (82 bytes), 16 unused DTMF
  memories, the RadioSpecific structure (per-document extras and the program's copy of the radio settings),
  a 9-byte image-state marker, the embedded radio image (format ftx1_image) and 512 or 13 padding bytes.
  Two layouts exist, told apart by the position of the image-state marker (a content test, never the file
  size): the old layout (firmware below 1.10) is 536,433 bytes with the marker at 418,664; the new layout is
  559,460 bytes with the marker at 430,427 because RadioSpecific and the image each grow. An old-layout document
  that the new program re-saved is 559,460 bytes long with the marker still at 418,664 and 23,027 zero bytes at
  the end; such a file is old layout with a tail. If the marker is at the new position and the file is at least
  559,460 bytes long, the layout is new, otherwise old. Field meaning, units and enums are in
  spec/dictionary/fields.json and enums.json; the rules that turn a document record into the radio document are
  not byte layout and live in the dictionary and the conformance corpus, not here.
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
    repeat-expr: 999
    doc: "Memory channels 1 to 999 (slot 0 to 998)."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: limit
    type: document_record
    repeat: expr
    repeat-expr: 100
    doc: "Fifty scan limit pairs (slot 999 to 1098)."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: vfo
    type: document_record
    repeat: expr
    repeat-expr: 90
    doc: "Two groups of 45 VFO band-stack records."
    -evidence: E
    -source: [vendor-file]
  - id: home
    type: document_record
    repeat: expr
    repeat-expr: 5
    doc: "HOME channels of the five band groups."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: common
    type: common
    size: 82
    doc: "Common data: dates, versions and unused flags."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: dtmf
    size: 528
    doc: "Sixteen DTMF memories of 33 bytes; unused, zero in every file seen."
    -evidence: E
    -source: [vendor-program, vendor-file]
  - id: radio_specific
    type: radio_specific
    size: 65729
    doc: "RadioSpecific structure (head): the base of the rt_copy offsets of the menu dictionaries."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: rs_inserted
    size: 11763
    if: _root.layout.is_new_layout
    doc: "Bytes the new structure inserts; absent in the old layout."
    -evidence: "?"
    -source: [vendor-program]
  - id: rs_end_data
    type: u1
    doc: "Last byte of the RadioSpecific structure."
    -evidence: "?"
    -source: [vendor-program]
  - id: image_state
    type: image_state
    doc: "Image-state marker; its position decides the layout."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: image
    type: ftx1_image
    size: "_root.layout.is_new_layout ? 129011 : 117248"
    doc: "The radio image, embedded verbatim; the layout of ftx1_image follows from its size."
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: image_extra
    size: "_root.layout.is_new_layout ? 13 : 512"
    doc: "Padding behind the image (512 bytes old, 13 bytes new)."
    -evidence: E
    -source: [vendor-file]
  - id: tail
    size-eos: true
    doc: "Zero bytes behind the structure of an old-layout document that the new program re-saved; empty otherwise."
    -evidence: E
    -source: [vendor-file]
instances:
  layout:
    pos: 0
    type: layout
    size: 0
    doc: "The layout probe: reads the two possible positions of the image-state marker."
    -evidence: C
    -source: [vendor-program, vendor-file]
types:
  layout:
    doc: "Decides the layout of the file by content: the image-state marker is at 418,664 in the old layout and at 430,427 in the new one. An old-layout document that was padded with zeros to the new size has its marker at the old position."
    instances:
      marker_old:
        io: _root._io
        pos: 418664
        type: str
        size: 9
        encoding: ASCII
        doc: "The nine bytes at the position of the image-state marker of the old layout."
        -evidence: C
        -source: [vendor-program, vendor-file]
      marker_new:
        io: _root._io
        pos: 430427
        type: str
        size: 9
        encoding: ASCII
        if: _root._io.size >= 559460
        doc: "The nine bytes at the position of the image-state marker of the new layout; read only when the file is long enough for it."
        -evidence: C
        -source: [vendor-program, vendor-file]
      is_new_layout:
        value: '_root._io.size >= 559460 and (marker_new == "READIMAGE" or marker_new == "NEWIMAGE-" or marker_new == "OLDIMAGE-")'
        doc: "True for the new layout: the marker sits at 430,427 and the file has at least 559,460 bytes. False selects the old layout, whose marker must then sit at 418,664 (image_state fails to parse otherwise)."
        -evidence: C
        -source: [vendor-program, vendor-file]
  radio_specific:
    doc: "The head of the RadioSpecific structure (65,729 bytes, the same in both layouts): per-channel filter records, the 5 MHz and emergency channels, the program's copies of the PMG, QMB and text blocks and of the radio settings blocks."
    seq:
    - id: df
      type: filter_record
      repeat: expr
      repeat-expr: 1210
      doc: "1,210 filter records. Index i < 1114 belongs to channel slot i (memory, limit and 5 MHz channels), index 1114 + h to HOME channel h; the rest is unused."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: pmg_df
      type: filter_record
      repeat: expr
      repeat-expr: 5
      doc: "Filter records of the five programmable memory groups."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: five_mhz
      type: document_record
      repeat: expr
      repeat-expr: 15
      doc: "The 15 US 5 MHz channels (slot 1099 to 1113) as document records; their filter records are rs_df entries 1099 to 1113."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: emergency
      type: document_record
      doc: "The emergency channel (slot 1114) as a document record."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_0000
      size: 256
      doc: "Where the radio image keeps its management and adjustment bytes. The program does not copy them here; zero in every file seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unknown_0100
      size: 12
      doc: "Where the radio image keeps the end of the adjustment bytes and the model select bytes; zero in every file seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: digital_radio_id
      type: digital_radio_id
      doc: "Five-character C4FM radio ID; the image copy is in MODEL SELECT."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unknown_2a7d
      size: 1
      doc: "First byte of the PMG block of the radio image; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: pmg_header
      type: pmg_header
      doc: "Count of programmable memory groups in use and one unexplained byte."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pmg
      type: document_record
      repeat: expr
      repeat-expr: 5
      doc: "The five programmable memory groups as document records (the image copy has 89-byte records); their filter records are rs_pmg_df."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_2c3d
      size: 1
      doc: "First byte of the QMB block of the radio image; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: qmb_active
      size: 1
      doc: "Second byte of the QMB block of the radio image, probably the active bank."
      -evidence: "?"
      -source: [vendor-file]
    - id: qmb
      type: ftx1_image::channel_record
      repeat: expr
      repeat-expr: 10
      doc: "Ten quick memory bank records in the radio image channel layout (the program refreshes them only from a radio read)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_2fb9
      size: 760
      doc: "Where the radio image keeps 760 reserved bytes in front of the CW keyer messages; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: keyer_texts
      type: keyer_texts
      doc: "Lengths and texts of the five CW keyer messages: the last 255 bytes of the TEXT MESSAGE block of the radio image."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: tuner
      size: 402
      doc: "Copy of the TUNER block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: menu_radio
      type: ftx1_image::menu_radio
      doc: "Copy of the MENU-RADIO block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: menu_cw
      type: ftx1_image::menu_cw
      doc: "Copy of the MENU-CW block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: menu_operation
      type: ftx1_image::menu_operation
      doc: "Copy of the MENU-OPERATION block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: menu_display
      type: ftx1_image::menu_display
      doc: "Copy of the MENU-DISPLAY block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: menu_extention
      type: ftx1_image::menu_extention
      doc: "Copy of the MENU-EXTENTION block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: menu_aprs
      type: ftx1_image::menu_aprs
      doc: "Copy of the MENU-APRS block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: menu_aprs_bcn
      type: ftx1_image::menu_aprs_bcn
      doc: "Copy of the MENU-APRS BCN block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: menu_aprs_fil
      type: ftx1_image::menu_aprs_fil
      doc: "Copy of the MENU-APRS FIL block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset
      type: ftx1_image::preset
      doc: "Copy of the PRESET block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: function
      type: ftx1_image::function
      doc: "Copy of the FUNCTION block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: band_select
      size: 13
      doc: "Copy of the BAND_SELECT block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: add
      type: ftx1_image::add
      doc: "Copy of the ADD block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: top
      type: ftx1_image::top
      doc: "Copy of the TOP block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: key
      size: 3
      doc: "Copy of the KEY block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: scope
      type: ftx1_image::scope
      doc: "Copy of the SCOPE block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: vfo
      type: ftx1_image::vfo
      doc: "Copy of the VFO block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: status
      type: ftx1_image::status_head
      doc: "Copy of the STATUS block of the radio image at image offset + 0xBDDE; the radio document takes its values from this copy."
      -evidence: E
      -source: [vendor-program, vendor-file]
  header:
    meta:
      endian: le
    doc: "The 94-byte StdHeader at the start of the file."
    seq:
    - id: header_size
      type: u1
      doc: "Size of this header, 94; the only byte of the file that is not data (an ASCII caret)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: radio_name
      size: 20
      doc: "\"Yaesu FTX-1\", zero padded; the program accepts any name that starts with it."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: guid
      size: 16
      doc: "Sixteen bytes the program neither writes nor reads; zero in every file seen. Exported as lower-case hex."
      -evidence: E
      -source: [vendor-file]
    - id: file_version
      type: u1
      doc: "File structure version, 5; the program refuses a larger value."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: radio_number
      size: 10
      doc: "\"FTX1\", zero padded."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: memory_offset
      type: u4le
      doc: "File offset of the memory channels (94)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: memory_count
      type: u4le
      doc: "Number of memory channels (999)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: memory_groups
      type: u1
      doc: "Number of memory groups (1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: limit_offset
      type: u4le
      doc: "File offset of the limit (PMS) channels (294,799)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: limit_count
      type: u4le
      doc: "Number of limit channels (100)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: limit_groups
      type: u1
      doc: "Number of limit groups (1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: home_offset
      type: u4le
      doc: "File offset of the HOME channels (350,849)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: home_count
      type: u4le
      doc: "Number of HOME channels (5)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: home_groups
      type: u1
      doc: "Number of HOME groups (1)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vfo_offset
      type: u4le
      doc: "File offset of the VFO records (324,299)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vfo_count
      type: u4le
      doc: "Number of VFO records per group (45)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vfo_groups
      type: u1
      doc: "Number of VFO groups (2: VFO A and VFO B)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dtmf_offset
      type: u4le
      doc: "File offset of the DTMF section (352,406)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dtmf_groups
      type: u1
      doc: "Number of DTMF memories (16)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: radio_specific_offset
      type: u4le
      doc: "File offset of the RadioSpecific structure (352,934)."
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
    doc: "The 295-byte StdMemory record that holds a memory, limit, VFO, HOME, 5 MHz, EMG or PMG channel of the document."
    seq:
    - id: used
      type: b1
      doc: "Slot holds a channel. The only validity flag; a deleted channel can keep stale data with the flag clear."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mgrp
      type: b1
      doc: "Channel belongs to the memory group (the M-Grp column of the program)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: show_alpha
      type: b1
      doc: "Show the name instead of the frequency."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: att
      type: b1
      doc: "Attenuator on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_inhibit
      type: b1
      doc: "Transmit inhibit; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: offset_reverse
      type: b1
      doc: "Offset reverse; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: clock_shift
      type: b1
      doc: "Clock shift; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: tx_narrow
      type: b1
      doc: "Narrow transmit; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rx
      type: u4le
      doc: "Receive frequency in Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx
      type: u4le
      doc: "Transmit frequency in Hz; the program keeps it consistent with direction and offset."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: offset
      type: u4le
      doc: "Repeater offset in Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: direction
      type: b7
      doc: "Offset direction: 0 simplex, 1 minus, 2 plus, 3 DUP-, 4 DUP+, 5 split, 6 ARS, 7 no transmit. 0, 1, 2, 5 and 6 are confirmed by the program; the others convert to nothing."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: reverse
      type: b1
      doc: "Reverse flag; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: mode
      type: b6
      doc: "RT Systems operating mode number; these are the program's own numbers, not CAT MD codes and not the radio image's codes."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: half_deviation
      type: b1
      doc: "Half deviation; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pager_enable
      type: b1
      doc: "Pager enable; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: name
      size: 30
      doc: "Channel name, up to 15 UTF-16 little-endian characters, zero padded; the radio shows 12 of them."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tone_mode
      type: b5
      doc: "Squelch type: 0 none, 1 tone, 2 T sql, 3 DCS, 8 reverse CTCSS, 14 pager and further values the FTX-1 conversion does not use."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: packet_speed
      type: b3
      doc: "Packet speed; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: ctcss_enc
      type: u1
      doc: "Index into the 50 CTCSS tones for transmit (the same table as the radio image); larger indexes are further tones of the program that the conversion keeps as the raw index."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: ctcss_dec
      type: u1
      doc: "Index into the CTCSS tones for receive; the conversion drops it."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dcs_low
      type: u1
      doc: "Low 8 bits of the DCS code index (the table of the program has 512 entries, the first 104 are the radio image's DCS codes); the index is dcs_high * 256 + dcs_low."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dcs_polarity
      type: b4
      doc: "DCS polarity; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dcs_high
      type: b2
      doc: "Bits 8 and 9 of the DCS code index (assumed from the member name; no file uses them)."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dcs_rx_high
      type: b2
      doc: "High bits of the receive DCS code; not used by the conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: step
      type: b7
      doc: "Tuning step index; mirrors tx_step in the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: auto_step
      type: b1
      doc: "Automatic step mode."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: ani
      type: u1
      doc: "ANI code select; not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: skip
      type: u1
      doc: "Scan setting: 0 scan, 1 skip, 2 priority scan. The radio document keeps 1 as scan_skip and any value above 1 as rt.skip_raw."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_power
      type: b4
      doc: "Transmit power index; 2 in every used channel of the files seen, not used by the FTX-1 conversion."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dtmf
      type: b4
      doc: "DTMF select; not used by the FTX-1 conversion."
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
      doc: "Bank number; 0xFF in used channels of the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: bank_channel_number
      type: u4le
      doc: "Channel number inside the bank; 0xFFFFFFFF in used channels of the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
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
      size: 4
      doc: "Network and radio-IC flags, S-meter squelch, pager frequency, bell type and receive DCS code of the shared record; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: ipo
      type: b2
      doc: "Front end: 0 IPO, 1 AMP 1, 2 AMP 2."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_76_0x04
      type: b1
      doc: "Unnamed bit of the radio-specific flag bytes; never set."
      -evidence: E
      -source: [vendor-file]
    - id: tuner
      type: b1
      doc: "Built-in tuner on."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: tx_clar
      type: b1
      doc: "TX clarifier on; carried to the radio only as a flag."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rx_clar
      type: b1
      doc: "RX clarifier on; carried to the radio only as a flag."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_76_0xc0
      type: b2
      doc: "Unnamed bits of the radio-specific flag bytes; never set."
      -evidence: E
      -source: [vendor-file]
    - id: sdx
      type: b1
      doc: "Super-DX on."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_77_0x02
      type: b1
      doc: "Unnamed bit of the radio-specific flag bytes; never set."
      -evidence: E
      -source: [vendor-file]
    - id: dnr
      type: b4
      doc: "Digital noise reduction level, 0 off and 1 to 10."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: digi_nar
      type: b1
      doc: "Narrow filter for the digital modes."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pkt_nar
      type: b1
      doc: "Narrow filter for the packet (DATA) modes."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rtty_nar
      type: b1
      doc: "RTTY narrow filter on."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: cw_nar
      type: b1
      doc: "CW narrow filter on."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: ssb_nar
      type: b1
      doc: "SSB narrow filter on."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_78_0xf8
      type: b5
      doc: "Unnamed bits of the radio-specific flag bytes; never set."
      -evidence: E
      -source: [vendor-file]
    - id: nb
      type: b4
      doc: "Noise blanker level, 0 off and 1 to 10."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unnamed_79_0xf0
      type: b4
      doc: "High nibble of the noise-blanker byte; never set."
      -evidence: E
      -source: [vendor-file]
    - id: dg_id_tx
      type: u1
      doc: "DG-ID for transmit."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dg_id_rx
      type: u1
      doc: "DG-ID for receive."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rpt_freq
      type: u4le
      doc: "Repeater frequency word of the radio-specific flags; zero in the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: name_extension
      size: 22
      doc: "Second name of up to 11 UTF-16 characters; never used by the FTX-1 programmer."
      -evidence: E
      -source: [vendor-file]
    - id: tx_step
      type: b6
      doc: "Transmit tuning step index; mirrors step in the files seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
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
  filter_record:
    meta:
      endian: le
    doc: "Per-channel filter and AGC data kept beside the document records in the RadioSpecific structure; the first 42 bytes have the layout of bytes 5 to 46 of the radio image channel record."
    seq:
    - id: ssb
      type: ftx1_image::mode_group_ssb
      doc: "SSB filter group, laid out like the group of the radio image channel record."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cw
      type: ftx1_image::mode_group_cw
      doc: "CW filter group."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rtty
      type: ftx1_image::mode_group_rtty
      doc: "RTTY filter group."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: data
      type: ftx1_image::mode_group_data
      doc: "DATA filter group."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: am
      type: ftx1_image::mode_group_am
      doc: "AM filter group."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: fm
      type: ftx1_image::mode_group_fm
      doc: "FM filter group."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: clar
      type: u2be
      doc: "Clarifier offset word of the channel; big-endian like the groups. Zero in most records."
      -evidence: E
      -source: [vendor-program, vendor-file]
  digital_radio_id:
    meta:
      endian: be
    doc: "Five-character C4FM radio ID in the RadioSpecific structure."
    seq:
    - id: id
      size: 5
      doc: "C4FM radio ID of five characters, the settings copy of the MODEL SELECT bytes of the radio image."
      -evidence: E
      -source: [vendor-program, vendor-file]
  pmg_header:
    meta:
      endian: be
    doc: "Count and data bytes in front of the five PMG document records."
    seq:
    - id: count
      type: u1
      doc: "Number of programmable memory groups in use (at most 5); the program increments it when a group is added."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: data
      type: u1
      doc: "Header byte of unknown meaning, the settings copy of the PMG header byte of the radio image."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
  keyer_texts:
    meta:
      endian: be
    doc: "Keyer message lengths and texts in the RadioSpecific structure."
    seq:
    - id: keyer_text_length
      type: u1
      repeat: expr
      repeat-expr: 5
      doc: "Length in characters of each CW keyer message (settings copy of the TEXT MESSAGE bytes)."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: keyer_text
      size: 50
      repeat: expr
      repeat-expr: 5
      doc: "The five CW keyer messages, 50 bytes each (settings copy)."
      -evidence: E
      -source: [vendor-program, vendor-file]
  image_state:
    meta:
      endian: be
    doc: "Nine ASCII bytes in front of the embedded radio image."
    seq:
    - id: marker
      size: 9
      type: str
      encoding: ASCII
      valid:
        any-of: ["\"READIMAGE\"", "\"NEWIMAGE-\"", "\"OLDIMAGE-\""]
      doc: "READIMAGE when the radio image was read from a radio, NEWIMAGE- for a factory template that never saw a radio, OLDIMAGE- after an import of an older file type."
      -evidence: C
      -source: [vendor-program, vendor-file]
