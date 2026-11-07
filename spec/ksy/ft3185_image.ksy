meta:
  id: ft3185_image
  title: Yaesu FT-3185 radio memory image
  endian: be
  bit-endian: be
  license: CC0-1.0
doc: |
  The 6,356-byte clone image of the FT-3185. The model code AH087N is in the first six bytes. The image is a gap-free sequence of
  the regions below; image bytes 16 to 47 are never transferred by the radio. Frequencies are four bytes of packed BCD, least
  significant byte first, in units of 10 Hz; Kaitai Struct has no BCD, so they are bytes here and the encoding is the type bcd_le of
  spec/dictionary/fields.json. Memory slot s has its flag byte at 480 + s (s < 200) or 680 + (s - 200), its record at 709 + 16 s or
  3909 + 16 (s - 200) and its name at 4396 + 8 s or 5996 + 8 (s - 200). Field meaning, units and enums are in the dictionary.
seq:
    - id: header
      type: header
      doc: "Model code (six ASCII bytes) and the region byte."
      -evidence: C
      -source: [vendor-program]
    - id: header_reserved
      size: 9
      doc: "Header bytes 7 to 15 (vendor members Reserved07 and Reserved08)."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: adjustment
      size: 32
      doc: "Factory adjustment values; the radio never sends these 32 bytes and the vendor program never writes them."
      -evidence: C
      -source: [vendor-program]
    - id: backup_a
      size: 11
      doc: "First part of the radio working-state block BackupData (bytes 48 to 58)."
      -evidence: E
      -source: [vendor-program, vendor-file, radio]
    - id: backup_arts
      type: backup_byte_59
      doc: "The ARTS bit of the working-state block."
      -evidence: C
      -source: [vendor-program]
    - id: backup_b
      size: 116
      doc: "Second part of the radio working-state block; changes on every read of the radio."
      -evidence: E
      -source: [vendor-program, vendor-file, radio]
    - id: set_mode
      type: set_mode
      doc: "Bytes 0 to 28 of the 112-byte set-mode block."
      -evidence: C
      -source: [vendor-program]
    - id: set_mode_reserved_a
      size: 9
      doc: "Set-mode bytes 29 to 37."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: set_mode_tail
      type: set_mode_tail
      doc: "Set-mode bytes 38 to 83: two working-state bytes and the function list."
      -evidence: C
      -source: [vendor-program]
    - id: set_mode_reserved_b
      size: 10
      doc: "Set-mode bytes 84 to 93."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: set_mode_reserved_c
      size: 18
      doc: "Set-mode bytes 94 to 111."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dtmf
      type: dtmf
      doc: "Ten 16-byte DTMF memories."
      -evidence: C
      -source: [vendor-program]
    - id: vfo
      type: channel_record
      repeat: expr
      repeat-expr: 1
      doc: "The VFO work channel: one channel record, no name."
      -evidence: C
      -source: [vendor-program]
    - id: home
      type: channel_record
      repeat: expr
      repeat-expr: 1
      doc: "The HOME channel record (the name is at 4380, the flags at 4388). The 2 m band is the only HOME of this radio."
      -evidence: C
      -source: [vendor-program]
    - id: mem_info
      type: mem_info
      repeat: expr
      repeat-expr: 200
      doc: "One flag byte per memory channel 0 to 199 (slot 0 is the priority row)."
      -evidence: C
      -source: [vendor-program]
    - id: limit_info
      type: mem_info
      repeat: expr
      repeat-expr: 20
      doc: "One flag byte per PMS slot, L0 U0 to L9 U9 (slots 200 to 219)."
      -evidence: C
      -source: [vendor-program]
    - id: extra_info
      type: mem_info
      repeat: expr
      repeat-expr: 9
      doc: "Nine flag bytes in the MEMINFO layout; zero in every image seen, purpose unknown (possibly the flags of VFO, HOME and PMG). Exported as other.extra_info."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: mem_chan
      type: channel_record
      repeat: expr
      repeat-expr: 200
      doc: "Memory channel records 0 to 199."
      -evidence: C
      -source: [vendor-program]
    - id: limit_chan
      type: channel_record
      repeat: expr
      repeat-expr: 20
      doc: "PMS records L0 U0 to L9 U9 (slots 200 to 219)."
      -evidence: C
      -source: [vendor-program]
    - id: reserved_1085
      size: 48
      doc: "Zero in every image."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pmg
      type: pmg
      doc: "Five PMG records and the PMG auto-scan, count and current bytes."
      -evidence: C
      -source: [vendor-program]
    - id: reserved_1108
      size: 20
      doc: "Zero in every image."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: home_name
      type: slot_name
      repeat: expr
      repeat-expr: 1
      doc: "The name of the HOME channel."
      -evidence: C
      -source: [vendor-program]
    - id: home_info
      type: mem_info
      repeat: expr
      repeat-expr: 1
      doc: "The flag byte of the HOME channel; the vendor program writes show-name only and never sets used."
      -evidence: C
      -source: [vendor-program]
    - id: reserved_1124
      size: 7
      doc: "Seven bytes of ff in every image."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: mem_names
      type: slot_name
      repeat: expr
      repeat-expr: 200
      doc: "Eight-byte names of the memory channels 0 to 199."
      -evidence: C
      -source: [vendor-program]
    - id: limit_names
      type: slot_name
      repeat: expr
      repeat-expr: 20
      doc: "Eight-byte names of the PMS slots."
      -evidence: C
      -source: [vendor-program]
    - id: reserved_180c
      size: 24
      doc: "Twenty-four bytes of ff in every image."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: wx_names
      type: slot_name
      repeat: expr
      repeat-expr: 10
      doc: "Ten eight-byte names of the weather channels; ff pads and marks an empty name and no vendor path fills them."
      -evidence: C
      -source: [vendor-program]
    - id: reserved_1874
      size: 16
      doc: "Ten bytes of zero followed by six bytes of ff in every image."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: reserved_1884
      size: 80
      doc: "Zero in every image."
      -evidence: E
      -source: [vendor-program, vendor-file]
types:
  header:
    doc: "The first seven bytes of the image: the model code and the region byte."
    seq:
    - id: model_code
      size: 6
      doc: "Model code, ASCII AH087N for the FT-3185 (the FTX-1 has AH084M); a format is recognised by it, never by file name or size."
      -evidence: C
      -source: [vendor-program]
    - id: region
      type: u1
      doc: "Region byte: 0x00 in images read from a radio, 0x10 in the vendor program factory template. Kept as the number."
      -evidence: E
      -source: [vendor-program, vendor-file, radio]
  backup_byte_59:
    doc: "The one byte of the radio working-state block that the vendor program edits: bit 1 is ARTS enabled."
    seq:
    - id: raw
      type: u1
      doc: "The byte as stored; the two views below are Kaitai value instances over it."
      -evidence: C
      -source: [vendor-program]
    instances:
      arts_enable:
        value: (raw & 2) != 0
        doc: "ARTS enabled (bit 1, mask 0x02); the vendor program sets or clears it on a write."
        -evidence: C
        -source: [vendor-program]
      byte_59_other:
        value: raw & 253
        doc: "The other seven bits (mask 0xFD), kept raw; their meaning is unknown."
        -evidence: E
        -source: [vendor-program, vendor-file]
  set_mode:
    doc: "Bytes 0 to 28 of the set-mode block: the values of the radio set-mode menu and two cursor bytes. Meaning, value codes and the vendor program copy are in menu_ft3185.json."
    seq:
    - id: apo
      type: u1
      doc: "Value of the set-mode item APO; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: ar_mod
      type: u1
      doc: "Value of the set-mode item AR MOD; the codes are in menu_ft3185.json."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: ar_int
      type: u1
      doc: "Value of the set-mode item AR INT; the codes are in menu_ft3185.json."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: beep
      type: u1
      doc: "Value of the set-mode item BEEP; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dimmer
      type: u1
      doc: "Value of the set-mode item DIMMER; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dtmf
      type: u1
      doc: "Value of the set-mode item DTMF; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dtmf_selection
      type: u1
      doc: "Set-mode byte that is no menu item (probably the DT TX cursor); zero in every file seen."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: dtmf_edit
      type: u1
      doc: "Set-mode byte that is no menu item (probably the DT MEM cursor); zero in every file seen."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: dt_dly
      type: u1
      doc: "Value of the set-mode item DT DLY; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dt_spd
      type: u1
      doc: "Value of the set-mode item DT SPD; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: mcgain
      type: u1
      doc: "Value of the set-mode item MCGAIN; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: prg_p1
      type: u1
      doc: "Value of the set-mode item PRG P1; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: prg_p2
      type: u1
      doc: "Value of the set-mode item PRG P2; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: prg_p3
      type: u1
      doc: "Value of the set-mode item PRG P3; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: prg_p4
      type: u1
      doc: "Value of the set-mode item PRG P4; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pag_cdr
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Value of the set-mode item PAG.CDR: two CTCSS tone numbers, 1 to 50 (1 = 67.0 Hz), the same list as enum ftx1.ctcss one-based."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: pag_cdt
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Value of the set-mode item PAG.CDT: two CTCSS tone numbers, 1 to 50 (1 = 67.0 Hz), the same list as enum ftx1.ctcss one-based."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rpt_ars
      type: u1
      doc: "Value of the set-mode item RPT.ARS; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: scn_rsm
      type: u1
      doc: "Value of the set-mode item SCN.RSM; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dw_rvt
      type: u1
      doc: "Value of the set-mode item DW.RVT; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: sql_exp
      type: u1
      doc: "Value of the set-mode item SQL.EXP; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: ts_mut
      type: u1
      doc: "Value of the set-mode item TS.MUT; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: ts_spd
      type: u1
      doc: "Value of the set-mode item TS.SPD; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: tot
      type: u1
      doc: "Value of the set-mode item TOT; the codes are in menu_ft3185.json."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: wx_alt
      type: u1
      doc: "Value of the set-mode item WX.ALT; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: wx_vol
      type: u1
      doc: "Value of the set-mode item WX.VOL; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: bclo
      type: u1
      doc: "Value of the set-mode item BCLO; the codes are in menu_ft3185.json."
      -evidence: E
      -source: [vendor-program, vendor-file]
  set_mode_tail:
    doc: "Bytes 38 to 83 of the set-mode block: two working-state bytes and the 44-byte function list (the F-menu)."
    seq:
    - id: memory_mode_list
      type: u1
      doc: "Radio working state without a dialog item; zero in every file seen."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: last_func_key
      type: u1
      doc: "Radio working state without a dialog item; zero in every file seen."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: function_list
      type: u1
      repeat: expr
      repeat-expr: 44
      doc: "Byte i belongs to menu item number i+1 (order of the operating manual, 1 APO to 44 WX VOL) and holds the F slot 1 to 9 the item is programmed on, 0 = not on the list. A value above 9 or two items on one slot is not a clean assignment: the 44 bytes stay raw."
      -evidence: E
      -source: [vendor-program, vendor-file]
  dtmf:
    doc: "Ten 16-byte DTMF auto-dialer memories."
    seq:
    - id: memories
      size: 16
      repeat: expr
      repeat-expr: 10
      doc: "Ten memories of 16 bytes: the characters 0-9, A-D, * and #, padded with - (0x2D) to 16; an empty memory is 16 zero bytes. Trailing - are removed when read; bytes that do not follow the rule stay raw. The manual lists nine memories (d1 to d9), the image holds ten."
      -evidence: E
      -source: [vendor-program, vendor-file, radio]
  mem_info:
    doc: "The flag byte of a memory slot; the same layout is used for the PMS slots, the HOME slot and the nine extra bytes."
    seq:
    - id: unnamed_0_0xf0
      type: b4
      doc: "High nibble; never written by the vendor program and zero in every file seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: scan_skip
      type: b1
      doc: "Slot is skipped by scan (0 scan, 1 skip)."
      -evidence: C
      -source: [vendor-program]
    - id: priority
      type: b1
      doc: "Priority channel marker. The radio sets it on one channel (channel 0 in radio-written files); the vendor program native writer does not set it and the bit can be lost on a vendor write."
      -evidence: C
      -source: [vendor-program, radio]
    - id: show_name
      type: b1
      doc: "The radio shows the name instead of the frequency."
      -evidence: C
      -source: [vendor-program, radio]
    - id: used
      type: b1
      doc: "The slot is in use. When clear, the rest of the slot (record and name) is left as it is."
      -evidence: C
      -source: [vendor-program]
  channel_record:
    doc: "The 16-byte memory record shared by memory channels, PMS slots, VFO, HOME and the PMG special memories."
    seq:
    - id: reference
      type: b2
      doc: "Two-bit field the radio writes as 3 (byte 0xE0) and the vendor document write gives as 0 (0x20); meaning unknown, kept as the number."
      -evidence: E
      -source: [vendor-program, radio]
    - id: auto_step
      type: b1
      doc: "Menu STEP is AUTO."
      -evidence: "?"
      -source: [vendor-program]
    - id: unnamed_0_0x10
      type: b1
      doc: "Unnamed bit; zero in every file seen."
      -evidence: E
      -source: [vendor-program, radio]
    - id: clock_shift
      type: b1
      doc: "Clock shift (menu CLK.TYP)."
      -evidence: "?"
      -source: [vendor-program]
    - id: narrow
      type: b1
      doc: "FM bandwidth: 0 wide, 1 narrow. Confirmed on the radio."
      -evidence: C
      -source: [vendor-program, radio]
    - id: step_change
      type: b1
      doc: "Set when the receive frequency is not a multiple of the step; the vendor program derives it on a write and ignores it on a read."
      -evidence: C
      -source: [vendor-program]
    - id: unnamed_0_0x01
      type: b1
      doc: "Unnamed bit; zero in every file seen."
      -evidence: E
      -source: [vendor-program, radio]
    - id: unnamed_1_0x80
      type: b1
      doc: "Unnamed bit of the vendor struct; no value is known."
      -evidence: "?"
      -source: [vendor-program]
    - id: bell
      type: b3
      doc: "Number of bell repetitions (menu BELL); zero in every file seen."
      -evidence: "?"
      -source: [vendor-program]
    - id: unnamed_1_0x0e
      type: b3
      doc: "Three unnamed bits; zero in every file seen."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: dcs_invert
      type: b1
      doc: "Inverted DCS decoding (menu DCS.RV)."
      -evidence: "?"
      -source: [vendor-program]
    - id: offset_dir
      type: b4
      doc: "Offset direction: 0 simplex, 1 minus, 2 plus, 3 split (the TX frequency is stored in the offset word)."
      -evidence: C
      -source: [vendor-program, radio]
    - id: step
      type: b4
      doc: "Synthesizer step index."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_power
      type: b4
      doc: "Transmit power nibble: 8 LOW (5 W), 9 LOW2 (20 W), 10 LOW3 (50 W), 2 HIGH (85 W). Radio-written channels also carry 0, which the vendor program shows as full power; a value outside the table stays a number."
      -evidence: C
      -source: [vendor-program, radio]
    - id: tone_mode
      type: b4
      doc: "Tone / squelch type (menu SQL.TYP). Values above 8 are read as 0 by the vendor program."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rx_freq
      size: 4
      doc: "Receive frequency: eight decimal digits in four bytes, least significant byte first (byte 4 holds the two lowest digits), unit 10 Hz. Bytes 00 50 57 14 are 14,575,000 x 10 Hz = 145.750 MHz. Writers truncate to 10 Hz; a nibble above 9 is not a digit and the word is kept raw."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: offset
      size: 4
      doc: "Offset magnitude in the same BCD encoding, or the transmit frequency when offset_dir is 3. Simplex channels keep a non-zero offset (600 kHz on 2 m: bytes 00 00 06 00)."
      -evidence: C
      -source: [vendor-program, radio]
    - id: rx_ctcss
      type: u1
      doc: "CTCSS decode tone: index into the 50 tones (0 = 67.0 Hz, 12 = 100.0 Hz)."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: tx_ctcss
      type: u1
      doc: "CTCSS encode tone: index into the same list."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: rx_dcs
      type: u1
      doc: "DCS decode code: index into the 104 DCS codes (0 = 023); no sample channel uses DCS."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: tx_dcs
      type: u1
      doc: "DCS encode code: index into the same list."
      -evidence: E
      -source: [vendor-program, vendor-file]
    instances:
      split:
        value: offset_dir == 3
        doc: "Split channel: offset_dir is 3 (Kaitai value instance)."
        -evidence: E
        -source: [vendor-program, radio]
  slot_name:
    doc: "The 8-byte name of a slot; the same layout is used for memory, PMS, HOME and weather names."
    seq:
    - id: text
      size: 8
      doc: "A name is up to six ASCII characters padded with blanks (0x20) to six, then ff ff; an empty name is ff x8. Reading: a first byte of ff is empty, otherwise bytes 0 to 5 with trailing blanks trimmed and bytes 6 and 7 ignored. Any 8 bytes that do not follow this rule stay raw. The radio shows the name only when show_name is set."
      -evidence: C
      -source: [vendor-program, vendor-file, radio]
  pmg:
    doc: "Five channel records and the three PMG control bytes."
    seq:
    - id: channels
      type: channel_record
      repeat: expr
      repeat-expr: 5
      doc: "Five PMG special memories in the channel layout, no names and no slot flags. The vendor program reads the first count records."
      -evidence: C
      -source: [vendor-program]
    - id: auto_scan
      type: u1
      doc: "PMG scan mode: 0 Manual, 1 Auto."
      -evidence: C
      -source: [vendor-program]
    - id: count
      type: u1
      doc: "Number of PMG special memories in use."
      -evidence: C
      -source: [vendor-program]
    - id: current
      type: u1
      doc: "Current PMG memory; the vendor program does not convert it. Factory documents hold 01 01 00, images read from a radio 00 00 00."
      -evidence: E
      -source: [vendor-program, vendor-file]
