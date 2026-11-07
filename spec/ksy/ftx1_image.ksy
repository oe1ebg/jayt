meta:
  id: ftx1_image
  title: Yaesu FTX-1 radio memory image
  endian: be
  bit-endian: be
  license: CC0-1.0
doc: |
  The 129,011-byte radio memory image of the FTX-1 (firmware 1.10 and later, layout "new") and the
  117,248-byte image of older firmware (layout "old"). Both layouts hold the same 28 blocks in the same
  order. Only STATUS differs in size (1,267 bytes old, 13,030 bytes new), so MEM-CH starts at 0x42E3 in the
  old layout and at 0x70D6 in the new one. The layout is selected by the stream size, so the same type
  parses both. Field meaning, units and enums are in spec/dictionary/fields.json and enums.json.
seq:
    - id: mgmt
      size: 10
      doc: "Per-radio management bytes; preserved, not decoded."
      -evidence: C
      -source: [vendor-program]
    - id: adj
      size: 255
      doc: "Factory adjustment values; preserved, never written."
      -evidence: C
      -source: [vendor-program]
    - id: model_select
      type: model_select
      size: 8
      doc: "Model and specification select bytes followed by the five-character C4FM radio ID."
      -evidence: C
      -source: [vendor-program]
    - id: band_stack
      type: band_stack
      size: 8040
      doc: "Two band stacks of 45 channel records each, then 30 unknown bytes."
      -evidence: C
      -source: [vendor-program]
    - id: mem_ch_info
      type: mem_ch_info
      size: 2119
      doc: "Channel numbers plus the used, skip, group and derived slot bitmaps."
      -evidence: C
      -source: [vendor-program]
    - id: home
      type: channel_record
      repeat: expr
      repeat-expr: 5
      doc: "Five HOME records, one per band group."
      -evidence: C
      -source: [vendor-program]
    - id: pmg
      type: pmg
      size: 448
      doc: "Programmable memory group header bytes and five channel records."
      -evidence: C
      -source: [vendor-program]
    - id: qmb
      type: qmb
      size: 892
      doc: "Quick memory bank header bytes and ten channel records."
      -evidence: C
      -source: [vendor-program]
    - id: text
      type: text_messages
      size: 1015
      doc: "CW keyer text messages: 760 reserved bytes, five lengths and five 50-byte texts."
      -evidence: C
      -source: [vendor-program]
    - id: tuner
      size: 402
      doc: "Built-in tuner data."
      -evidence: C
      -source: [vendor-program]
    - id: menu_radio
      size: 279
      doc: "Menu group RADIO values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_cw
      size: 34
      doc: "Menu group CW values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_operation
      size: 108
      doc: "Menu group OPERATION values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_display
      size: 43
      doc: "Menu group DISPLAY values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_extention
      size: 49
      doc: "Menu group EXTENTION values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_aprs
      size: 414
      doc: "Menu group APRS values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_aprs_bcn
      size: 342
      doc: "Menu group APRS beacon values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_aprs_fil
      size: 199
      doc: "Menu group APRS filter values."
      -evidence: C
      -source: [vendor-program]
    - id: preset
      type: preset
      size: 146
      doc: "Five presets of 29 bytes each plus one trailing byte."
      -evidence: C
      -source: [vendor-program]
    - id: function
      size: 129
      doc: "Function, scope, mic, VOX and CW settings."
      -evidence: C
      -source: [vendor-program]
    - id: band_select
      size: 13
      doc: "Band select bytes."
      -evidence: C
      -source: [vendor-program]
    - id: add
      size: 128
      doc: "Additional settings, including the APRS emergency beacon flag."
      -evidence: C
      -source: [vendor-program]
    - id: top
      type: top
      size: 10
      doc: "Top screen settings: ten bytes, one of them named."
      -evidence: C
      -source: [vendor-program]
    - id: key
      size: 3
      doc: "Key assignment bytes."
      -evidence: C
      -source: [vendor-program]
    - id: scope
      type: scope
      size: 144
      doc: "Scope frequency tables: two tables of 18 frequencies."
      -evidence: C
      -source: [vendor-program]
    - id: vfo
      type: vfo
      size: 181
      doc: "Two VFO work channel records plus three bytes."
      -evidence: C
      -source: [vendor-program]
    - id: status
      type: status
      size: "_io.size == 129011 ? 13030 : 1267"
      doc: "Radio status block; the first 1,267 bytes are the same in both layouts, the new layout appends 11,763 bytes whose meaning is unknown."
      -evidence: C
      -source: [vendor-program]
    - id: mem_ch
      type: mem_ch
      size: 100125
      doc: "1,125 channel records in five slot categories."
      -evidence: C
      -source: [vendor-program, vendor-file]
types:
  model_select:
    doc: "Three model and specification select bytes followed by the five-character C4FM radio ID."
    seq:
    - id: unknown_0
      size: 3
      doc: "Model and specification select bytes; the value 31 5b 00 is in every file that carries radio data and ADMS-19 reads only the third byte."
      -evidence: E
      -source: [vendor-file]
    - id: digital_radio_id
      size: 5
      doc: "C4FM radio ID of five alphanumeric characters, set per radio; ADMS-19 reads its first character as RadioId."
      -evidence: E
      -source: [vendor-program, vendor-file]
  band_stack:
    doc: "Two band stacks of 45 channel records (VFO A, VFO B) followed by 30 unknown bytes; record index is level * 15 + band."
    seq:
    - id: vfo_a
      type: channel_record
      repeat: expr
      repeat-expr: 45
      doc: "Band stack of VFO A: 3 levels of 15 bands, record index = level * 15 + band (enum ftx1.band_stack_band)."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: vfo_b
      type: channel_record
      repeat: expr
      repeat-expr: 45
      doc: "Band stack of VFO B, laid out like the one of VFO A."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: tail
      size: 30
      doc: "Thirty bytes after the stacks; zero in factory-template files, bytes 26 and 28 are 2 and 1 in radio reads, meaning unknown."
      -evidence: E
      -source: [vendor-file]
  pmg:
    doc: "Programmable memory group header (three bytes) followed by five channel records."
    seq:
    - id: unknown_0
      type: u1
      doc: "Header byte that is zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: count
      type: u1
      doc: "Number of groups in use, at most 5; the vendor program increments it when a group is added."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: data
      type: u1
      doc: "Header byte of unknown meaning: 3 in radio reads and 0 in factory-template files."
      -evidence: "?"
      -source: [vendor-file]
    - id: channels
      type: channel_record
      repeat: expr
      repeat-expr: 5
      doc: "Five group records in the channel layout; an unused record is all zero."
      -evidence: E
      -source: [vendor-program, vendor-file]
  qmb:
    doc: "Quick memory bank header (two bytes) followed by ten channel records."
    seq:
    - id: unknown_0
      type: u1
      doc: "Header byte that is zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: active
      type: u1
      doc: "Probably the active bank: 1 in radio reads and 0 in factory-template files."
      -evidence: "?"
      -source: [vendor-file]
    - id: channels
      type: channel_record
      repeat: expr
      repeat-expr: 10
      doc: "Ten bank records in the channel layout; the number in use follows the QMB CHANNELS menu item (5 or 10)."
      -evidence: E
      -source: [vendor-program, vendor-file]
  text_messages:
    doc: "Reserved bytes, five keyer message lengths and five 50-byte keyer messages."
    seq:
    - id: reserved
      size: 760
      doc: "Zero in every file seen; purpose unknown."
      -evidence: E
      -source: [vendor-file]
    - id: keyer_text_length
      type: u1
      repeat: expr
      repeat-expr: 5
      doc: "Length in characters of each of the five keyer messages."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: keyer_text
      size: 50
      repeat: expr
      repeat-expr: 5
      doc: "Five keyer messages of 50 ASCII characters, padded with spaces or zero bytes."
      -evidence: E
      -source: [vendor-program, vendor-file]
  preset:
    doc: "Five presets of 29 bytes (12-byte name, 15 setting bytes, 2 spare bytes) and one trailing byte."
    seq:
    - id: preset0_name
      size: 12
      doc: "Name of preset 1 as text; shown with the menu settings in a later slice."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset0_data
      size: 15
      doc: "Fifteen setting bytes of preset 1 (CAT-1 rate, timeout, AGC delays, filters and others); decoded with the menu items."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset0_spare
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two bytes after the settings of preset 1; zero in all but one radio read."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset1_name
      size: 12
      doc: "Name of preset 2 as text; shown with the menu settings in a later slice."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset1_data
      size: 15
      doc: "Fifteen setting bytes of preset 2 (CAT-1 rate, timeout, AGC delays, filters and others); decoded with the menu items."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset1_spare
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two bytes after the settings of preset 2; zero in all but one radio read."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset2_name
      size: 12
      doc: "Name of preset 3 as text; shown with the menu settings in a later slice."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset2_data
      size: 15
      doc: "Fifteen setting bytes of preset 3 (CAT-1 rate, timeout, AGC delays, filters and others); decoded with the menu items."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset2_spare
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two bytes after the settings of preset 3; zero in all but one radio read."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset3_name
      size: 12
      doc: "Name of preset 4 as text; shown with the menu settings in a later slice."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset3_data
      size: 15
      doc: "Fifteen setting bytes of preset 4 (CAT-1 rate, timeout, AGC delays, filters and others); decoded with the menu items."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset3_spare
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two bytes after the settings of preset 4; zero in all but one radio read."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset4_name
      size: 12
      doc: "Name of preset 5 as text; shown with the menu settings in a later slice."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset4_data
      size: 15
      doc: "Fifteen setting bytes of preset 5 (CAT-1 rate, timeout, AGC delays, filters and others); decoded with the menu items."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: preset4_spare
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two bytes after the settings of preset 5; zero in all but one radio read."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: end_byte
      type: u1
      doc: "Single byte after the five presets; zero in every file seen."
      -evidence: E
      -source: [vendor-file]
  top:
    doc: "Ten bytes of top screen settings, one of them named."
    seq:
    - id: unknown_0
      size: 2
      doc: "Two bytes; byte 1 is 2 in factory-template files and 0 in radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: display_style
      type: u1
      doc: "Display style, probably the start-up screen; 2 in factory-template files and 0 in radio reads."
      -evidence: "?"
      -source: [vendor-file]
    - id: unknown_3
      size: 7
      doc: "Seven bytes; byte 5 of the block is 0 in factory-template files and 1 in radio reads."
      -evidence: E
      -source: [vendor-file]
  scope:
    doc: "Two tables of 18 big-endian frequencies, stored as one list of 36."
    seq:
    - id: freq_tables
      type: u4
      repeat: expr
      repeat-expr: 36
      doc: "First 18: last-used frequency per band zone; last 18: constant default tuning frequency per band zone (30 kHz to 430 MHz)."
      -evidence: E
      -source: [vendor-program, vendor-file]
  vfo:
    doc: "Two VFO work channel records followed by three bytes."
    seq:
    - id: work_channels
      type: channel_record
      repeat: expr
      repeat-expr: 2
      doc: "Operating state of the two VFOs in the channel layout; differs from read to read."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unknown_tail
      size: 3
      doc: "Three bytes with the value 01 01 01 in every file that carries radio data."
      -evidence: E
      -source: [vendor-file]
  status:
    doc: "STATUS: the 1,267-byte head, then the bytes the new layout inserts."
    seq:
    - id: head
      type: status_head
      size: 1267
      doc: "The head of STATUS that both layouts share."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: extra
      size-eos: true
      doc: "The 11,763 bytes that the new layout inserts after the head; empty in the old layout."
      -evidence: "?"
      -source: [vendor-program]
  status_head:
    doc: "The first 1,267 bytes of STATUS, the whole block in the old layout; the new layout appends 11,763 bytes."
    seq:
    - id: memory_mode
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Probably a (MAIN, SUB) pair of memory-mode flags."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_2
      size: 2
      doc: "Two bytes, 32 32 in every file that carries radio data."
      -evidence: E
      -source: [vendor-file]
    - id: vfo_band
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Probably a (MAIN, SUB) pair of band numbers."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_6
      size: 4
      doc: "Four bytes, 00 00 01 01 in every file that carries radio data."
      -evidence: E
      -source: [vendor-file]
    - id: page_item_selected
      type: u1
      doc: "Selected item of a display page; 0x80 in factory-template files and 0 in radio reads."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: zero_11
      size: 1
      doc: "One byte, 0 in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: rf_squelch
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Probably a (MAIN, SUB) pair of RF squelch levels; ff ff in every file seen."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: squelch
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Probably a (MAIN, SUB) pair of squelch levels."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: volume
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Probably a (MAIN, SUB) pair of volume levels."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_18
      size: 24
      doc: "Twenty-four bytes that are non-zero in every file that carries radio data."
      -evidence: E
      -source: [vendor-file]
    - id: band_memory
      type: channel_record
      repeat: expr
      repeat-expr: 2
      doc: "Two channel records, probably the stacked VFO states of previously used bands; zero in factory-template files."
      -evidence: "?"
      -source: [vendor-file]
    - id: unknown_220
      size: 26
      doc: "Twenty-six bytes that are zero in factory-template files; bytes 20 and 21 hold 01 04 or 01 05 in radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: zero_246
      size: 360
      doc: "Zero in every file seen."
      -evidence: E
      -source: [vendor-file]
    - id: last_uhf_copy
      size: 4
      doc: "Four bytes that repeat the last-used UHF frequency as a big-endian word; zero in factory-template files."
      -evidence: E
      -source: [vendor-file]
    - id: zero_610
      size: 657
      doc: "Zero in every file seen."
      -evidence: E
      -source: [vendor-file]
  mem_ch:
    doc: "1,125 channel records of 89 bytes in five consecutive slot categories."
    seq:
    - id: normal
      type: channel_record
      repeat: expr
      repeat-expr: 999
      doc: "Normal memory channels 1 to 999."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: pms
      type: channel_record
      repeat: expr
      repeat-expr: 100
      doc: "Programmable memory scan limit pairs L1/U1 to L50/U50."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: five_mhz
      type: channel_record
      repeat: expr
      repeat-expr: 15
      doc: "The 15 US 5 MHz channels."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: emg
      type: channel_record
      doc: "The single emergency channel."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: wx
      type: channel_record
      repeat: expr
      repeat-expr: 10
      doc: "The ten weather channels."
      -evidence: C
      -source: [vendor-program, vendor-file]
  channel_record:
    doc: "The 89-byte memory record shared by memory channels, HOME and other image blocks."
    seq:
    - id: tag
      type: b1
      doc: "Name-display flag; RT Systems resets it on write and it is 0 in all sample channels."
      -evidence: E
      -source: [vendor-file]
    - id: ipo
      type: b2
      doc: "Receiver front end: 0 IPO, 1 AMP1, 2 AMP2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode
      type: b5
      doc: "Operating mode as the radio memory encodes it, not the CAT code."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: sdx
      type: b1
      doc: "Super-DX on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: digi_nar
      type: b1
      doc: "Narrow filter for the DIGI family (C4FM uses it)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: att
      type: b1
      doc: "Attenuator on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_1_0x10
      type: b1
      doc: "RX clarifier on according to the RT Systems struct; ADMS-19 has no member for it."
      -evidence: E
      -source: [vendor-file]
    - id: unnamed_1_0x08
      type: b1
      doc: "TX clarifier on according to the RT Systems struct; ADMS-19 has no member for it."
      -evidence: E
      -source: [vendor-file]
    - id: tuner
      type: b1
      doc: "Built-in antenna tuner on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_1_0x02
      type: b1
      doc: "Unnamed bit that the RT Systems struct lists but never uses; meaning unknown."
      -evidence: "?"
      -source: [vendor-program]
    - id: ant
      type: b1
      doc: "Antenna select flag; RT Systems resets it on write and it is never set."
      -evidence: E
      -source: [vendor-file]
    - id: rpt
      type: b2
      doc: "Offset direction: 0 minus, 1 simplex, 2 plus, 3 ARS."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_2_0x30
      type: b2
      doc: "Two unnamed bits that the RT Systems struct lists but never uses; meaning unknown."
      -evidence: "?"
      -source: [vendor-program]
    - id: dnr
      type: b4
      doc: "Digital noise reduction level, 0 OFF and 1 to 10."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: ssb_nar
      type: b1
      doc: "SSB narrow filter on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cw_nar
      type: b1
      doc: "CW narrow filter on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rtty_nar
      type: b1
      doc: "RTTY narrow filter on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: pkt_nar
      type: b1
      doc: "DATA narrow filter on; PSK uses this bit."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: split
      type: b1
      doc: "The separate TX frequency at +83 is in use."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tone
      type: b3
      doc: "Squelch type: 0 OFF, 1 ENC, 2 TSQ, 3 DCS, 4 PR FREQ, 5 REV TONE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_4_0xf0
      type: b4
      doc: "High nibble of the noise-blanker byte; no name anywhere and never set."
      -evidence: E
      -source: [vendor-file]
    - id: nb
      type: b4
      doc: "Noise blanker level, 0 OFF and 1 to 10."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: ssb
      type: mode_group_ssb
      doc: "Per-mode filter group SSB with its own flags and positions."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cw
      type: mode_group_cw
      doc: "Per-mode filter group CW with its own flags and positions."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rtty
      type: mode_group_rtty
      doc: "Per-mode filter group RTTY with its own flags and positions."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: data
      type: mode_group_data
      doc: "Per-mode filter group DATA with its own flags and positions."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: am
      type: mode_group_am
      doc: "Per-mode filter group AM with its own flags and positions."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: fm
      type: mode_group_fm
      doc: "Per-mode filter group FM with its own flags and positions."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rpt_freq
      type: u4be
      doc: "Repeater shift amount field; always 0 in sample channels and units unknown."
      -evidence: E
      -source: [vendor-file]
    - id: ctcss
      type: u1
      doc: "Index into the 50 CTCSS tones."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dcs
      type: u1
      doc: "Index into the 104 DCS codes."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: clar
      type: u2be
      doc: "Clarifier offset word; no GUI control and 0 in all samples."
      -evidence: E
      -source: [vendor-file]
    - id: freq
      type: u4be
      doc: "Receive or operating frequency in Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: name_raw
      size: 24
      doc: "Channel name, 12 UTF-16BE code units padded with spaces; kept as bytes so stale or invalid content never stops the parse."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: freq_tx
      type: u4be
      doc: "Transmit frequency in Hz; meaningful only when the split bit is set."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dg_id_rx
      type: u1
      doc: "DG-ID for receive, 0 to 99."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dg_id_tx
      type: u1
      doc: "DG-ID for transmit, 0 to 99."
      -evidence: C
      -source: [vendor-program, vendor-file]
    instances:
      name:
        value: name_raw.to_s("UTF-16BE")
        doc: "The name as text (raises on invalid UTF-16; read name_raw then)."
        -evidence: C
        -source: [vendor-program, vendor-file]
  mode_group_ssb:
    doc: "Nine-byte filter group of the SSB mode family."
    seq:
    - id: notch
      type: b1
      doc: "SSB manual notch on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont
      type: b1
      doc: "SSB contour on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_0_0x20
      type: b1
      doc: "Unnamed bit; the vendor program has no SSB member for it and it is never set."
      -evidence: E
      -source: [vendor-file]
    - id: agc
      type: b3
      doc: "AGC mode of this group (0 OFF, 1 AUTO, 2 FAST, 3 MID, 4 SLOW)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: bkin
      type: b1
      doc: "SSB break-in on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dnf
      type: b1
      doc: "SSB digital notch filter on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont_freq
      type: u2be
      doc: "Contour position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: notch_freq
      type: u2be
      doc: "Notch position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: width_freq
      type: u2be
      doc: "Filter width in Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: shift_freq
      type: s2be
      doc: "IF shift in Hz, signed."
      -evidence: C
      -source: [vendor-program, vendor-file]
  mode_group_cw:
    doc: "Nine-byte filter group of the CW mode family."
    seq:
    - id: notch
      type: b1
      doc: "CW manual notch on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont
      type: b1
      doc: "CW contour on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: apf
      type: b1
      doc: "CW audio peak filter on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: agc
      type: b3
      doc: "AGC mode of this group (0 OFF, 1 AUTO, 2 FAST, 3 MID, 4 SLOW)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: bkin
      type: b1
      doc: "CW break-in on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dnf
      type: b1
      doc: "CW digital notch filter on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont_freq
      type: u2be
      doc: "Contour position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: notch_freq
      type: u2be
      doc: "Notch position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: width_freq
      type: u2be
      doc: "Filter width in Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: shift_freq
      type: s2be
      doc: "IF shift in Hz, signed."
      -evidence: C
      -source: [vendor-program, vendor-file]
  mode_group_rtty:
    doc: "Nine-byte filter group of the RTTY mode family."
    seq:
    - id: notch
      type: b1
      doc: "RTTY manual notch on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont
      type: b1
      doc: "RTTY contour on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_0_0x20
      type: b1
      doc: "Unnamed bit; the vendor program has no RTTY member for it and it is never set."
      -evidence: E
      -source: [vendor-file]
    - id: agc
      type: b3
      doc: "AGC mode of this group (0 OFF, 1 AUTO, 2 FAST, 3 MID, 4 SLOW)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_0_0x02
      type: b1
      doc: "Unnamed bit; the vendor program has no RTTY member for it and it is never set."
      -evidence: E
      -source: [vendor-file]
    - id: dnf
      type: b1
      doc: "RTTY digital notch filter on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont_freq
      type: u2be
      doc: "Contour position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: notch_freq
      type: u2be
      doc: "Notch position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: width_freq
      type: u2be
      doc: "Filter width in Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: shift_freq
      type: s2be
      doc: "IF shift in Hz, signed."
      -evidence: C
      -source: [vendor-program, vendor-file]
  mode_group_data:
    doc: "Nine-byte filter group of the DATA mode family."
    seq:
    - id: notch
      type: b1
      doc: "DATA manual notch on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont
      type: b1
      doc: "DATA contour on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_0_0x20
      type: b1
      doc: "Unnamed bit; the vendor program has no DATA member for it and it is never set."
      -evidence: E
      -source: [vendor-file]
    - id: agc
      type: b3
      doc: "AGC mode of this group (0 OFF, 1 AUTO, 2 FAST, 3 MID, 4 SLOW)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_0_0x02
      type: b1
      doc: "Unnamed bit; the vendor program has no DATA member for it and it is never set."
      -evidence: E
      -source: [vendor-file]
    - id: dnf
      type: b1
      doc: "DATA digital notch filter on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont_freq
      type: u2be
      doc: "Contour position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: notch_freq
      type: u2be
      doc: "Notch position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: width_freq
      type: u2be
      doc: "Filter width in Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: shift_freq
      type: s2be
      doc: "IF shift in Hz, signed."
      -evidence: C
      -source: [vendor-program, vendor-file]
  mode_group_am:
    doc: "Five-byte filter group of the AM mode family, without width and shift."
    seq:
    - id: notch
      type: b1
      doc: "AM manual notch on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont
      type: b1
      doc: "AM contour on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_0_0x20
      type: b1
      doc: "Unnamed bit; the vendor program has no AM member for it and it is never set."
      -evidence: E
      -source: [vendor-file]
    - id: agc
      type: b3
      doc: "AGC mode of this group (0 OFF, 1 AUTO, 2 FAST, 3 MID, 4 SLOW)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: bkin
      type: b1
      doc: "AM break-in on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dnf
      type: b1
      doc: "AM digital notch filter on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cont_freq
      type: u2be
      doc: "Contour position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: notch_freq
      type: u2be
      doc: "Notch position, stored in units of 10 Hz."
      -evidence: C
      -source: [vendor-program, vendor-file]
  mode_group_fm:
    doc: "One-byte filter group of the FM mode family."
    seq:
    - id: unnamed_0_0xe0
      type: b3
      doc: "Bits 5-7 of the FM group byte; the RT Systems struct marks them unused and they are never set."
      -evidence: E
      -source: [vendor-file]
    - id: agc
      type: b3
      doc: "AGC mode of this group (0 OFF, 1 AUTO, 2 FAST, 3 MID, 4 SLOW)."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: bkin
      type: b1
      doc: "FM break-in on."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unnamed_0_0x01
      type: b1
      doc: "Bit 0 of the FM group byte; the RT Systems struct marks it unused and it is never set."
      -evidence: E
      -source: [vendor-file]
  mem_ch_info:
    doc: "Two channel-number words followed by fifteen 141-byte slot bitmaps; in every bitmap slot g is bit (g mod 8) of byte floor(g/8), least significant bit first (bits 1125-1127 are padding)."
    seq:
    - id: vfo_l_ch_no
      type: u2be
      doc: "Last memory channel number (1-based) of one VFO side; which side is not settled."
      -evidence: "?"
      -source: [vendor-program]
    - id: vfo_r_ch_no
      type: u2be
      doc: "Last memory channel number (1-based) of the other VFO side; which side is not settled."
      -evidence: "?"
      -source: [vendor-program]
    - id: used
      size: 141
      doc: "Bit g is set when slot g holds a channel; the only validity flag."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: scan_skip
      size: 141
      doc: "Bit g is set when slot g is skipped by scan."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mgrp
      size: 141
      doc: "Bit g is set when slot g belongs to the memory group."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: reserved00
      size: 141
      doc: "Reserved bitmap, always zero."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mag_all
      size: 141
      doc: "Derived: slot frequency lies in any known range; recomputed by ADMS-19 on save."
      -evidence: E
      -source: [vendor-file]
    - id: mag_hf
      size: 141
      doc: "Derived: slot frequency lies in an amateur HF range."
      -evidence: E
      -source: [vendor-file]
    - id: mag_50
      size: 141
      doc: "Derived: slot frequency lies in 50.0 to 54.0 MHz."
      -evidence: E
      -source: [vendor-file]
    - id: mag_air
      size: 141
      doc: "Derived: slot frequency lies in 118 to 137 MHz."
      -evidence: E
      -source: [vendor-file]
    - id: mag_vhf
      size: 141
      doc: "Derived: slot frequency lies in 137 to 174 MHz."
      -evidence: E
      -source: [vendor-file]
    - id: mag_uhf
      size: 141
      doc: "Derived: slot frequency lies in 400 to 470 MHz."
      -evidence: E
      -source: [vendor-file]
    - id: reserved01
      size: 141
      doc: "Reserved bitmap 1 of 4, always zero."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: reserved02
      size: 141
      doc: "Reserved bitmap 2 of 4, always zero."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: reserved03
      size: 141
      doc: "Reserved bitmap 3 of 4, always zero."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: reserved04
      size: 141
      doc: "Reserved bitmap 4 of 4, always zero."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mag_mgrp
      size: 141
      doc: "Derived: slot is in the memory group and has a valid frequency."
      -evidence: E
      -source: [vendor-file]
