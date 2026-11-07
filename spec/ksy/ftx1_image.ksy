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
      type: menu_radio
      size: 279
      doc: "Menu group RADIO values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_cw
      type: menu_cw
      size: 34
      doc: "Menu group CW values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_operation
      type: menu_operation
      size: 108
      doc: "Menu group OPERATION values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_display
      type: menu_display
      size: 43
      doc: "Menu group DISPLAY values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_extention
      type: menu_extention
      size: 49
      doc: "Menu group EXTENTION values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_aprs
      type: menu_aprs
      size: 414
      doc: "Menu group APRS values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_aprs_bcn
      type: menu_aprs_bcn
      size: 342
      doc: "Menu group APRS beacon values."
      -evidence: C
      -source: [vendor-program]
    - id: menu_aprs_fil
      type: menu_aprs_fil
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
      type: function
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
      type: add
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
  menu_radio:
    doc: "Menu groups 01 (RADIO SETTING): mode SSB, AM, FM, DATA, RTTY and DIGITAL items with the per-group counters."
    seq:
    - id: mode_ssb_af_treble_gain
      type: s1
      doc: "Value of menu item 01-01-01 AF TREBLE GAIN of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_af_middle_tone_gain
      type: s1
      doc: "Value of menu item 01-01-02 AF MIDDLE TONE GAIN of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_af_bass_gain
      type: s1
      doc: "Value of menu item 01-01-03 AF BASS GAIN of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_agc_fast_delay
      type: u1
      doc: "Value of menu item 01-01-04 AGC FAST DELAY of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_agc_mid_delay
      type: u1
      doc: "Value of menu item 01-01-05 AGC MID DELAY of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_agc_slow_delay
      type: u1
      doc: "Value of menu item 01-01-06 AGC SLOW DELAY of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_lcut_freq
      type: u1
      doc: "Value of menu item 01-01-07 LCUT FREQ of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_lcut_slope
      type: u1
      doc: "Value of menu item 01-01-08 LCUT SLOPE of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_hcut_freq
      type: u1
      doc: "Value of menu item 01-01-09 HCUT FREQ of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_hcut_slope
      type: u1
      doc: "Value of menu item 01-01-10 HCUT SLOPE of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_usb_out_level
      type: u1
      doc: "Value of menu item 01-01-11 USB OUT LEVEL of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_tx_bpf_sel
      type: u1
      doc: "Value of menu item 01-01-12 TX BPF SEL of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_mod_source
      type: u1
      doc: "Value of menu item 01-01-13 MOD SOURCE of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_usb_mod_gain
      type: u1
      doc: "Value of menu item 01-01-14 USB MOD GAIN of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_rptt_select
      type: u1
      doc: "Value of menu item 01-01-15 RPTT SELECT of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_nar_width
      type: u1
      doc: "Value of menu item 01-01-16 NAR WIDTH of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_cw_auto_mode
      type: u1
      doc: "Value of menu item 01-01-17 CW AUTO MODE of MODE SSB."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_ssb_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the MODE SSB menu group; the radio keeps it, the vendor program never reads it."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mode_am_af_treble_gain
      type: s1
      doc: "Value of menu item 01-02-01 AF TREBLE GAIN of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_af_middle_tone_gain
      type: s1
      doc: "Value of menu item 01-02-02 AF MIDDLE TONE GAIN of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_af_bass_gain
      type: s1
      doc: "Value of menu item 01-02-03 AF BASS GAIN of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_agc_fast_delay
      type: u1
      doc: "Value of menu item 01-02-04 AGC FAST DELAY of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_agc_mid_delay
      type: u1
      doc: "Value of menu item 01-02-05 AGC MID DELAY of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_agc_slow_delay
      type: u1
      doc: "Value of menu item 01-02-06 AGC SLOW DELAY of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_lcut_freq
      type: u1
      doc: "Value of menu item 01-02-07 LCUT FREQ of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_lcut_slope
      type: u1
      doc: "Value of menu item 01-02-08 LCUT SLOPE of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_hcut_freq
      type: u1
      doc: "Value of menu item 01-02-09 HCUT FREQ of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_hcut_slope
      type: u1
      doc: "Value of menu item 01-02-10 HCUT SLOPE of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_usb_out_level
      type: u1
      doc: "Value of menu item 01-02-11 USB OUT LEVEL of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_tx_bpf_sel
      type: u1
      doc: "Value of menu item 01-02-12 TX BPF SEL of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_mod_source
      type: u1
      doc: "Value of menu item 01-02-13 MOD SOURCE of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_usb_mod_gain
      type: u1
      doc: "Value of menu item 01-02-14 USB MOD GAIN of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_rptt_select
      type: u1
      doc: "Value of menu item 01-02-15 RPTT SELECT of MODE AM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_am_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the MODE AM menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mode_fm_af_treble_gain
      type: s1
      doc: "Value of menu item 01-03-01 AF TREBLE GAIN of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_af_middle_tone_gain
      type: s1
      doc: "Value of menu item 01-03-02 AF MIDDLE TONE GAIN of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_af_bass_gain
      type: s1
      doc: "Value of menu item 01-03-03 AF BASS GAIN of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_agc_fast_delay
      type: u1
      doc: "Value of menu item 01-03-04 AGC FAST DELAY of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_agc_mid_delay
      type: u1
      doc: "Value of menu item 01-03-05 AGC MID DELAY of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_agc_slow_delay
      type: u1
      doc: "Value of menu item 01-03-06 AGC SLOW DELAY of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_lcut_freq
      type: u1
      doc: "Value of menu item 01-03-07 LCUT FREQ of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_lcut_slope
      type: u1
      doc: "Value of menu item 01-03-08 LCUT SLOPE of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_hcut_freq
      type: u1
      doc: "Value of menu item 01-03-09 HCUT FREQ of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_hcut_slope
      type: u1
      doc: "Value of menu item 01-03-10 HCUT SLOPE of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_usb_out_level
      type: u1
      doc: "Value of menu item 01-03-11 USB OUT LEVEL of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_mod_source
      type: u1
      doc: "Value of menu item 01-03-12 MOD SOURCE of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_usb_mod_gain
      type: u1
      doc: "Value of menu item 01-03-13 USB MOD GAIN of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_rptt_select
      type: u1
      doc: "Value of menu item 01-03-14 RPTT SELECT of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_rpt_shift_28mhz
      type: u1
      doc: "Value of menu item 01-03-16 RPT SHIFT(28MHz) of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_rpt_shift_50mhz
      type: u2
      doc: "Value of menu item 01-03-17 RPT SHIFT(50MHz) of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_rpt_shift_144mhz
      type: u2
      doc: "Value of menu item 01-03-18 RPT SHIFT(144MHz) of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_rpt_shift_430mhz
      type: u2
      doc: "Value of menu item 01-03-19 RPT SHIFT(430MHz) of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm2
      type: u1
      repeat: expr
      repeat-expr: 3
      doc: "Three bytes after the FM menu items (DCS RX/TX reverse, PR frequency?); the vendor program does not send them. Seen 0, 0, 13 in a radio read."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: dtmf_delay
      type: u1
      doc: "DTMF delay code; matched to menu item 01-03-26 by name only."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: dtmf_speed
      type: u1
      doc: "DTMF speed code; matched to menu item 01-03-27 by name only."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mode_fm_dtmf_memory1
      size: 16
      doc: "Value of menu item 01-03-28 DTMF MEMORY1 of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_dtmf_memory2
      size: 16
      doc: "Value of menu item 01-03-29 DTMF MEMORY2 of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_dtmf_memory3
      size: 16
      doc: "Value of menu item 01-03-30 DTMF MEMORY3 of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_dtmf_memory4
      size: 16
      doc: "Value of menu item 01-03-31 DTMF MEMORY4 of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_dtmf_memory5
      size: 16
      doc: "Value of menu item 01-03-32 DTMF MEMORY5 of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_dtmf_memory6
      size: 16
      doc: "Value of menu item 01-03-33 DTMF MEMORY6 of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_dtmf_memory7
      size: 16
      doc: "Value of menu item 01-03-34 DTMF MEMORY7 of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_dtmf_memory8
      size: 16
      doc: "Value of menu item 01-03-35 DTMF MEMORY8 of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_fm_dtmf_memory9
      size: 16
      doc: "Value of menu item 01-03-36 DTMF MEMORY9 of MODE FM."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: fmdtmf_9
      size: 16
      doc: "Tenth DTMF memory of 16 characters; matched to menu item 01-03-37 by name only, the vendor program sends only the first nine."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mode_fm_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the MODE FM menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mode_data_af_treble_gain
      type: s1
      doc: "Value of menu item 01-04-01 AF TREBLE GAIN of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_af_middle_tone_gain
      type: s1
      doc: "Value of menu item 01-04-02 AF MIDDLE TONE GAIN of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_af_bass_gain
      type: s1
      doc: "Value of menu item 01-04-03 AF BASS GAIN of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_agc_fast_delay
      type: u1
      doc: "Value of menu item 01-04-04 AGC FAST DELAY of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_agc_mid_delay
      type: u1
      doc: "Value of menu item 01-04-05 AGC MID DELAY of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_agc_slow_delay
      type: u1
      doc: "Value of menu item 01-04-06 AGC SLOW DELAY of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_lcut_freq
      type: u1
      doc: "Value of menu item 01-04-07 LCUT FREQ of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_lcut_slope
      type: u1
      doc: "Value of menu item 01-04-08 LCUT SLOPE of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_hcut_freq
      type: u1
      doc: "Value of menu item 01-04-09 HCUT FREQ of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_hcut_slope
      type: u1
      doc: "Value of menu item 01-04-10 HCUT SLOPE of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_usb_out_level
      type: u1
      doc: "Value of menu item 01-04-11 USB OUT LEVEL of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_tx_bpf_sel
      type: u1
      doc: "Value of menu item 01-04-12 TX BPF SEL of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_mod_source
      type: u1
      doc: "Value of menu item 01-04-13 MOD SOURCE of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_usb_mod_gain
      type: u1
      doc: "Value of menu item 01-04-14 USB MOD GAIN of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_rptt_select
      type: u1
      doc: "Value of menu item 01-04-15 RPTT SELECT of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_nar_width
      type: u1
      doc: "Value of menu item 01-04-16 NAR WIDTH of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_psk_tone
      type: u1
      doc: "Value of menu item 01-04-17 PSK TONE of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_data_shift_ssb
      type: u2
      doc: "Value of menu item 01-04-18 DATA SHIFT (SSB) of MODE DATA."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_data_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the MODE DATA menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_af_treble_gain
      type: s1
      doc: "Value of menu item 01-05-01 AF TREBLE GAIN of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_af_middle_tone_gain
      type: s1
      doc: "Value of menu item 01-05-02 AF MIDDLE TONE GAIN of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_af_bass_gain
      type: s1
      doc: "Value of menu item 01-05-03 AF BASS GAIN of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_agc_fast_delay
      type: u1
      doc: "Value of menu item 01-05-04 AGC FAST DELAY of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_agc_mid_delay
      type: u1
      doc: "Value of menu item 01-05-05 AGC MID DELAY of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_agc_slow_delay
      type: u1
      doc: "Value of menu item 01-05-06 AGC SLOW DELAY of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_lcut_freq
      type: u1
      doc: "Value of menu item 01-05-07 LCUT FREQ of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_lcut_slope
      type: u1
      doc: "Value of menu item 01-05-08 LCUT SLOPE of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_hcut_freq
      type: u1
      doc: "Value of menu item 01-05-09 HCUT FREQ of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_hcut_slope
      type: u1
      doc: "Value of menu item 01-05-10 HCUT SLOPE of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_usb_out_level
      type: u1
      doc: "Value of menu item 01-05-11 USB OUT LEVEL of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_rptt_select
      type: u1
      doc: "Value of menu item 01-05-12 RPTT SELECT of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_nar_width
      type: u1
      doc: "Value of menu item 01-05-13 NAR WIDTH of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_mark_frequency
      type: u1
      doc: "Value of menu item 01-05-14 MARK FREQUENCY of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_shift_frequency
      type: u1
      doc: "Value of menu item 01-05-15 SHIFT FREQUENCY of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_polarity_tx
      type: u1
      doc: "Value of menu item 01-05-16 POLARITY-TX of MODE RTTY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_rtty_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the MODE RTTY menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: digital_digital_popup
      type: u1
      doc: "Value of menu item 01-06-01 DIGITAL POPUP of DIGITAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: digital_location_service
      type: u1
      doc: "Value of menu item 01-06-02 LOCATION SERVICE of DIGITAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: digital_standby_beep
      type: u1
      doc: "Value of menu item 01-06-03 STANDBY BEEP of DIGITAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_266
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: mode_digital_counter
      type: u1
      repeat: expr
      repeat-expr: 1
      doc: "Counter byte at the end of the DIGITAL menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_269
      size: 10
      doc: "10 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
  menu_cw:
    doc: "Menu groups 02 (CW SETTING): mode CW and keyer items."
    seq:
    - id: mode_cw_af_treble_gain
      type: s1
      doc: "Value of menu item 02-01-01 AF TREBLE GAIN of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_af_middle_tone_gain
      type: s1
      doc: "Value of menu item 02-01-02 AF MIDDLE TONE GAIN of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_af_bass_gain
      type: s1
      doc: "Value of menu item 02-01-03 AF BASS GAIN of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_agc_fast_delay
      type: u1
      doc: "Value of menu item 02-01-04 AGC FAST DELAY of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_agc_mid_delay
      type: u1
      doc: "Value of menu item 02-01-05 AGC MID DELAY of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_agc_slow_delay
      type: u1
      doc: "Value of menu item 02-01-06 AGC SLOW DELAY of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_lcut_freq
      type: u1
      doc: "Value of menu item 02-01-07 LCUT FREQ of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_lcut_slope
      type: u1
      doc: "Value of menu item 02-01-08 LCUT SLOPE of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_hcut_freq
      type: u1
      doc: "Value of menu item 02-01-09 HCUT FREQ of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_hcut_slope
      type: u1
      doc: "Value of menu item 02-01-10 HCUT SLOPE of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_usb_out_level
      type: u1
      doc: "Value of menu item 02-01-11 USB OUT LEVEL of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_rptt_select
      type: u1
      doc: "Value of menu item 02-01-12 RPTT SELECT of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_nar_width
      type: u1
      doc: "Value of menu item 02-01-13 NAR WIDTH of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_pc_keying
      type: u1
      doc: "Value of menu item 02-01-14 PC KEYING of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_cw_bk_in_type
      type: u1
      doc: "Value of menu item 02-01-15 CW BK-IN TYPE of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_cw_freq_display
      type: u1
      doc: "Value of menu item 02-01-16 CW FREQ DISPLAY of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_qsk_delay_time
      type: u1
      doc: "Value of menu item 02-01-17 QSK DELAY TIME of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_cw_indicator
      type: u1
      doc: "Value of menu item 02-01-18 CW INDICATOR of MODE CW."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mode_cw_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the MODE CW menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: keyer_keyer_type
      type: u1
      doc: "Value of menu item 02-02-01 KEYER TYPE of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_keyer_dot_dash
      type: u1
      doc: "Value of menu item 02-02-02 KEYER DOT/DASH of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_cw_weight
      type: u1
      doc: "Value of menu item 02-02-03 CW WEIGHT of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_number_style
      type: u1
      doc: "Value of menu item 02-02-04 NUMBER STYLE of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_contest_number
      type: u2
      doc: "Value of menu item 02-02-05 CONTEST NUMBER of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_cw_memory_1
      type: u1
      doc: "Value of menu item 02-02-06 CW MEMORY 1 of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_cw_memory_2
      type: u1
      doc: "Value of menu item 02-02-07 CW MEMORY 2 of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_cw_memory_3
      type: u1
      doc: "Value of menu item 02-02-08 CW MEMORY 3 of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_cw_memory_4
      type: u1
      doc: "Value of menu item 02-02-09 CW MEMORY 4 of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_cw_memory_5
      type: u1
      doc: "Value of menu item 02-02-10 CW MEMORY 5 of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: keyer_repeat_interval
      type: u1
      doc: "Value of menu item 02-02-11 REPEAT INTERVAL of KEYER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cw_keyer_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the KEYER menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
  menu_operation:
    doc: "Menu group 03 (OPERATION SETTING): general, band scan, RX-DSP, TX audio, TX general, key/dial and option items."
    seq:
    - id: general_beep_level
      type: u1
      doc: "Value of menu item 03-01-01 BEEP LEVEL of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_rf_sql_vr
      type: u1
      doc: "Value of menu item 03-01-02 RF/SQL VR of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_tun_lin_port_select
      type: u1
      doc: "Value of menu item 03-01-03 TUN/LIN PORT SELECT of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_tuner_select
      type: u1
      doc: "Value of menu item 03-01-04 TUNER SELECT of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_cat_1_rate
      type: u1
      doc: "Value of menu item 03-01-05 CAT-1 RATE of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_cat_1_time_out_timer
      type: u1
      doc: "Value of menu item 03-01-06 CAT-1 TIME OUT TIMER of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_cat_1_cat_3_stop_bit
      type: u1
      doc: "Value of menu item 03-01-07 CAT-1 CAT-3 STOP BIT of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_cat_2_rate
      type: u1
      doc: "Value of menu item 03-01-08 CAT-2 RATE of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_cat_2_time_out_timer
      type: u1
      doc: "Value of menu item 03-01-09 CAT-2 TIME OUT TIMER of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_cat_3_rate
      type: u1
      doc: "Value of menu item 03-01-10 CAT-3 RATE of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_cat_3_time_out_timer
      type: u1
      doc: "Value of menu item 03-01-11 CAT-3 TIME OUT TIMER of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_tx_time_out_timer
      type: u1
      doc: "Value of menu item 03-01-12 TX TIME OUT TIMER of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_ref_freq_adj
      type: s1
      doc: "Value of menu item 03-01-13 REF FREQ ADJ of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_charge_control
      type: u1
      doc: "Value of menu item 03-01-14 CHARGE CONTROL of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_sub_band_mute
      type: u1
      doc: "Value of menu item 03-01-15 SUB BAND MUTE of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_speaker_select
      type: u1
      doc: "Value of menu item 03-01-16 SPEAKER SELECT of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the GENERAL menu group; 0x0400 in factory-template files."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: band_scan_qmb_ch
      type: u1
      doc: "Value of menu item 03-02-01 QMB CH of BAND-SCAN."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: band_scan_band_stack
      type: u1
      doc: "Value of menu item 03-02-02 BAND STACK of BAND-SCAN."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: band_scan_band_edge
      type: u1
      doc: "Value of menu item 03-02-03 BAND EDGE of BAND-SCAN."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: band_scan_scan_resume
      type: u1
      doc: "Value of menu item 03-02-04 SCAN RESUME of BAND-SCAN."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_22
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: band_scan_counter
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the BAND-SCAN menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: rx_dsp_if_notch_width
      type: u1
      doc: "Value of menu item 03-03-01 IF NOTCH WIDTH of RX-DSP."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rx_dsp_nb_rejection
      type: u1
      doc: "Value of menu item 03-03-02 NB REJECTION of RX-DSP."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rx_dsp_nb_width
      type: u1
      doc: "Value of menu item 03-03-03 NB WIDTH of RX-DSP."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rx_dsp_apf_width
      type: u1
      doc: "Value of menu item 03-03-04 APF WIDTH of RX-DSP."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rx_dsp_contour_level
      type: s1
      doc: "Value of menu item 03-03-05 CONTOUR LEVEL of RX-DSP."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rx_dsp_contour_width
      type: u1
      doc: "Value of menu item 03-03-06 CONTOUR WIDTH of RX-DSP."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: rxdsp_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the RX-DSP menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: tx_audio_amc_release_time
      type: u1
      doc: "Value of menu item 03-04-01 AMC RELEASE TIME of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_prmtrc_eq1_freq
      type: u1
      doc: "Value of menu item 03-04-02 PRMTRC EQ1 FREQ of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_prmtrc_eq1_level
      type: s1
      doc: "Value of menu item 03-04-03 PRMTRC EQ1 LEVEL of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_prmtrc_eq1_bwth
      type: u1
      doc: "Value of menu item 03-04-04 PRMTRC EQ1 BWTH of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_prmtrc_eq2_freq
      type: u1
      doc: "Value of menu item 03-04-05 PRMTRC EQ2 FREQ of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_prmtrc_eq2_level
      type: s1
      doc: "Value of menu item 03-04-06 PRMTRC EQ2 LEVEL of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_prmtrc_eq2_bwth
      type: u1
      doc: "Value of menu item 03-04-07 PRMTRC EQ2 BWTH of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_prmtrc_eq3_freq
      type: u1
      doc: "Value of menu item 03-04-08 PRMTRC EQ3 FREQ of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_prmtrc_eq3_level
      type: s1
      doc: "Value of menu item 03-04-09 PRMTRC EQ3 LEVEL of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_prmtrc_eq3_bwth
      type: u1
      doc: "Value of menu item 03-04-10 PRMTRC EQ3 BWTH of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_p_prmtrc_eq1_freq
      type: u1
      doc: "Value of menu item 03-04-11 P PRMTRC EQ1 FREQ of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_p_prmtrc_eq1_level
      type: s1
      doc: "Value of menu item 03-04-12 P PRMTRC EQ1 LEVEL of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_p_prmtrc_eq1_bwth
      type: u1
      doc: "Value of menu item 03-04-13 P PRMTRC EQ1 BWTH of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_p_prmtrc_eq2_freq
      type: u1
      doc: "Value of menu item 03-04-14 P PRMTRC EQ2 FREQ of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_p_prmtrc_eq2_level
      type: s1
      doc: "Value of menu item 03-04-15 P PRMTRC EQ2 LEVEL of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_p_prmtrc_eq2_bwth
      type: u1
      doc: "Value of menu item 03-04-16 P PRMTRC EQ2 BWTH of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_p_prmtrc_eq3_freq
      type: u1
      doc: "Value of menu item 03-04-17 P PRMTRC EQ3 FREQ of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_p_prmtrc_eq3_level
      type: s1
      doc: "Value of menu item 03-04-18 P PRMTRC EQ3 LEVEL of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_p_prmtrc_eq3_bwth
      type: u1
      doc: "Value of menu item 03-04-19 P PRMTRC EQ3 BWTH of TX AUDIO."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_audio_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the TX AUDIO menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: tx_general_max_power_bat
      type: u1
      doc: "Value of menu item 03-05-01 MAX POWER (BAT) of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_qrp_mode
      type: u1
      doc: "Value of menu item 03-05-02 QRP MODE of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_hf_max_power
      type: u1
      doc: "Value of menu item 03-05-03 HF MAX POWER of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_50m_max_power
      type: u1
      doc: "Value of menu item 03-05-04 50M MAX POWER of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_70m_max_power
      type: u1
      doc: "Value of menu item 03-05-05 70M MAX POWER of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_144m_max_power
      type: u1
      doc: "Value of menu item 03-05-06 144M MAX POWER of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_430m_max_power
      type: u1
      doc: "Value of menu item 03-05-07 430M MAX POWER of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_am_hf_50_max_power
      type: u1
      doc: "Value of menu item 03-05-08 AM HF/50 MAX POWER of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_63
      size: 1
      doc: "1 byte of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: tx_general_am_v_u_max_power
      type: u1
      doc: "Value of menu item 03-05-09 AM V/U MAX POWER of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_vox_select
      type: u1
      doc: "Value of menu item 03-05-10 VOX SELECT of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_emergency_freq_tx
      type: u1
      doc: "Value of menu item 03-05-11 EMERGENCY FREQ TX of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_tx_inhibit
      type: u1
      doc: "Value of menu item 03-05-12 TX INHIBIT of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_meter_detector
      type: u1
      doc: "Value of menu item 03-05-13 METER DETECTOR of TX GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_dither
      type: u1
      doc: "Value of menu item 03-01-17 DITHER of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: tx_general_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the TX GENERAL menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: key_dial_ssb_cw_dial_step
      type: u1
      doc: "Value of menu item 03-06-01 SSB/CW DIAL STEP of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_rtty_psk_dial_step
      type: u1
      doc: "Value of menu item 03-06-02 RTTY/PSK DIAL STEP of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_fm_dial_step
      type: u1
      doc: "Value of menu item 03-06-03 FM DIAL STEP of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_ch_step
      type: u1
      doc: "Value of menu item 03-06-04 CH STEP of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_am_ch_step
      type: u1
      doc: "Value of menu item 03-06-05 AM CH STEP of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_fm_ch_step
      type: u1
      doc: "Value of menu item 03-06-06 FM CH STEP of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_main_steps_per_rev
      type: u1
      doc: "Value of menu item 03-06-07 MAIN STEPS PER REV. of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_mic_p1
      type: u1
      doc: "Value of menu item 03-06-08 MIC P1 of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_mic_p2
      type: u1
      doc: "Value of menu item 03-06-09 MIC P2 of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_mic_p3
      type: u1
      doc: "Value of menu item 03-06-10 MIC P3 of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_mic_p4
      type: u1
      doc: "Value of menu item 03-06-11 MIC P4 of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_mic_up
      type: u1
      doc: "Value of menu item 03-06-12 MIC UP of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_mic_down
      type: u1
      doc: "Value of menu item 03-06-13 MIC DOWN of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: key_dial_mic_scan
      type: u1
      doc: "Value of menu item 03-06-14 MIC SCAN of KEY/DIAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_86
      size: 1
      doc: "1 byte of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: key_dial_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the KEY/DIAL menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: option_tuner_type_sel_ant1
      type: u1
      doc: "Value of menu item 03-07-01 TUNER TYPE SEL ANT1 of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_tuner_type_sel_ant2
      type: u1
      doc: "Value of menu item 03-07-02 TUNER TYPE SEL ANT2 of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_ant2_operation
      type: u1
      doc: "Value of menu item 03-07-03 ANT2 OPERATION of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_hf_max_power
      type: u1
      doc: "Value of menu item 03-07-05 HF MAX POWER of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_50m_max_power
      type: u1
      doc: "Value of menu item 03-07-06 50M MAX POWER of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_70m_max_power
      type: u1
      doc: "Value of menu item 03-07-07 70M MAX POWER of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_144m_max_power
      type: u1
      doc: "Value of menu item 03-07-08 144M MAX POWER of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_430m_max_power
      type: u1
      doc: "Value of menu item 03-07-09 430M MAX POWER of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_am_max_power
      type: u1
      doc: "Value of menu item 03-07-10 AM MAX POWER of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_98
      size: 1
      doc: "1 byte of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: option_am_v_u_max_power
      type: u1
      doc: "Value of menu item 03-07-11 AM V/U MAX POWER of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_gps
      type: u1
      doc: "Value of menu item 03-07-12 GPS of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: option_gps_pinning
      type: u1
      doc: "Value of menu item 03-07-13 GPS PINNING of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: bluetooth_device_list
      type: u1
      doc: "Byte at the position of the Bluetooth device list; the vendor program does not send it."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: option_gps_baudrate
      type: u1
      doc: "Value of menu item 03-07-14 GPS BAUDRATE of OPTION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: bluetooth
      type: u1
      doc: "Bluetooth on/off; matched to menu item 11-01-01 by name only."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: bluetooth_audio
      type: u1
      doc: "Bluetooth audio mode; matched to menu item 11-01-04 by name only."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: option_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the OPTION menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
  menu_display:
    doc: "Menu group 04 (DISPLAY SETTING): display, unit, scope and VFO colour items."
    seq:
    - id: display_my_call
      size: 10
      doc: "Value of menu item 04-01-01 MY CALL of DISPLAY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: my_call_sign_10_11
      size: 2
      doc: "The two bytes after the ten characters of MY CALL; the vendor program does not send them."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: display_my_call_time
      type: u1
      doc: "Value of menu item 04-01-02 MY CALL TIME of DISPLAY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: display_pop_up_time
      type: u1
      doc: "Value of menu item 04-01-03 POP-UP TIME of DISPLAY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: display_screen_saver
      type: u1
      doc: "Value of menu item 04-01-04 SCREEN SAVER of DISPLAY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: display_screen_saver_bat
      type: u1
      doc: "Value of menu item 04-01-05 SCREEN SAVER(BAT) of DISPLAY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: display_saver_type
      type: u1
      doc: "Value of menu item 04-01-06 SAVER TYPE of DISPLAY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: display_auto_power_off
      type: u1
      doc: "Value of menu item 04-01-07 AUTO POWER OFF of DISPLAY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: display_led_dimmer
      type: u1
      doc: "Value of menu item 04-01-08 LED DIMMER of DISPLAY."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: display_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the DISPLAY menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unit_position_unit
      type: u1
      doc: "Value of menu item 04-02-01 POSITION UNIT of UNIT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unit_distance_unit
      type: u1
      doc: "Value of menu item 04-02-02 DISTANCE UNIT of UNIT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unit_speed_unit
      type: u1
      doc: "Value of menu item 04-02-03 SPEED UNIT of UNIT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unit_altitude_unit
      type: u1
      doc: "Value of menu item 04-02-04 ALTITUDE UNIT of UNIT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unit_temp_unit
      type: u1
      doc: "Value of menu item 04-02-05 TEMP UNIT of UNIT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unit_rain_unit
      type: u1
      doc: "Value of menu item 04-02-06 RAIN UNIT of UNIT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unit_wind_unit
      type: u1
      doc: "Value of menu item 04-02-07 WIND UNIT of UNIT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unit_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the UNIT menu group; it changed in a radio session without a menu change."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: scope_rbw
      type: u1
      doc: "Value of menu item 04-03-01 RBW of SCOPE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: scope_scope_ctr
      type: u1
      doc: "Value of menu item 04-03-02 SCOPE CTR of SCOPE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: scope_2d_disp_sensitivity
      type: u1
      doc: "Value of menu item 04-03-03 2D DISP SENSITIVITY of SCOPE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: scope_3dss_disp_sensitivity
      type: u1
      doc: "Value of menu item 04-03-04 3DSS DISP SENSITIVITY of SCOPE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: scope_average
      type: u1
      doc: "Value of menu item 04-03-05 AVERAGE of SCOPE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: scope_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the SCOPE menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: vfo_ind_color_vmi_color_vfo
      type: u1
      doc: "Value of menu item 04-04-01 VMI COLOR VFO of VFO IND COLOR."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_38
      size: 1
      doc: "1 byte of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: vfo_ind_color_vmi_color_memory
      type: u1
      doc: "Value of menu item 04-04-02 VMI COLOR MEMORY of VFO IND COLOR."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vfo_ind_color_vmi_color_clar
      type: u1
      doc: "Value of menu item 04-04-03 VMI COLOR CLAR of VFO IND COLOR."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vfo_color_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the VFO IND COLOR menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
  menu_extention:
    doc: "Menu group 05 (EXTENSION SETTING): time zone, GPS time set, my position and its display strings."
    seq:
    - id: date_time_my_position_time_zone
      type: u1
      doc: "Value of menu item 05-01-01 TIME ZONE of DATE&TIME / MY POSITION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: date_time_my_position_gps_time_set
      type: u1
      doc: "Value of menu item 05-01-07 GPS TIME SET of DATE&TIME / MY POSITION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: date_time_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter of the DATE&TIME menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: date_time_my_position_my_position
      type: u1
      doc: "Value of menu item 05-01-08 MY POSITION of DATE&TIME / MY POSITION."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: position_latitude_text
      size: 17
      doc: "MY POSITION latitude as the display string with degree sign and punctuation, 17 bytes."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: position_longitude_text
      size: 17
      doc: "MY POSITION longitude as the display string with degree sign and punctuation, 17 bytes."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unknown_39
      size: 10
      doc: "10 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
  menu_aprs:
    doc: "Menu group 06 (APRS SETTING): general, message template, symbol and digipeater path items."
    seq:
    - id: general_modem_select
      type: u1
      doc: "Value of menu item 06-01-01 MODEM SELECT of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_modem_type
      type: u1
      doc: "Value of menu item 06-01-02 MODEM TYPE of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_aprs_af_mute
      type: u1
      doc: "Value of menu item 06-01-03 APRS AF MUTE of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: general_aprs_tx_delay
      type: u1
      doc: "Value of menu item 06-01-04 APRS TX DELAY of GENERAL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: aprs_call_sign
      size: 6
      doc: "APRS call sign, six characters; with the SSID byte it forms menu item 06-01-05."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: aprsssid
      type: u1
      doc: "APRS SSID byte; with the call sign it forms menu item 06-01-05."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unknown_11
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: aprs_text_blank3750
      size: 64
      doc: "64-byte text-like area between the APRS call sign and the destination; the vendor program names it blank and does not send it."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_77
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: aprs_radio_id
      size: 6
      doc: "Fixed APRS destination text of six characters; matched to menu item 06-01-09 by name only."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_85
      size: 3
      doc: "3 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: msg_template_message_text1
      size: 16
      doc: "Value of menu item 06-02-01 MESSAGE TEXT1 of MSG TEMPLATE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_template_message_text2
      size: 16
      doc: "Value of menu item 06-02-02 MESSAGE TEXT2 of MSG TEMPLATE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_template_message_text3
      size: 16
      doc: "Value of menu item 06-02-03 MESSAGE TEXT3 of MSG TEMPLATE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_template_message_text4
      size: 16
      doc: "Value of menu item 06-02-04 MESSAGE TEXT4 of MSG TEMPLATE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_template_message_text5
      size: 16
      doc: "Value of menu item 06-02-05 MESSAGE TEXT5 of MSG TEMPLATE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_template_message_text6
      size: 16
      doc: "Value of menu item 06-02-06 MESSAGE TEXT6 of MSG TEMPLATE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_template_message_text7
      size: 16
      doc: "Value of menu item 06-02-07 MESSAGE TEXT7 of MSG TEMPLATE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_template_message_text8
      size: 16
      doc: "Value of menu item 06-02-08 MESSAGE TEXT8 of MSG TEMPLATE."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: message_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the MSG TEMPLATE menu group; it changed in a radio session without a menu change."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: my_symbol_my_symbol
      type: u1
      doc: "Value of menu item 06-03-01 MY SYMBOL of MY SYMBOL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: my_symbol_icon1
      size: 2
      doc: "Value of menu item 06-03-02 ICON1 of MY SYMBOL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: my_symbol_icon2
      size: 2
      doc: "Value of menu item 06-03-03 ICON2 of MY SYMBOL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: my_symbol_icon3
      size: 2
      doc: "Value of menu item 06-03-04 ICON3 of MY SYMBOL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: my_symbol_user
      size: 2
      doc: "Value of menu item 06-03-05 USER of MY SYMBOL."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_227
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: digi_path_path_select
      type: u1
      doc: "Value of menu item 06-04-01 PATH SELECT of DIGI PATH."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: digipeater_list
      size: 7
      repeat: expr
      repeat-expr: 26
      doc: "Digipeater path list of 26 texts of seven characters; the vendor program does not send it."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unknown_412
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
  menu_aprs_bcn:
    doc: "Menu group 07 (APRS BEACON): beacon, auto beacon, smart beaconing and beacon text items."
    seq:
    - id: beacon_set_beacon_type
      type: u1
      doc: "Value of menu item 07-01-01 BEACON TYPE of BEACON SET.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_set_info_ambiguity
      type: u1
      doc: "Value of menu item 07-01-02 INFO AMBIGUITY of BEACON SET.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_set_info_speed_course
      type: u1
      doc: "Value of menu item 07-01-03 INFO SPEED/COURSE of BEACON SET.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_set_info_altitude
      type: u1
      doc: "Value of menu item 07-01-04 INFO ALTITUDE of BEACON SET.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_set_position_comment
      type: u1
      doc: "Value of menu item 07-01-05 POSITION COMMENT of BEACON SET.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_setting_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the BEACON SET. menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: auto_beacon_interval_time
      type: u1
      doc: "Value of menu item 07-02-01 INTERVAL TIME of AUTO BEACON."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: auto_beacon_proportional
      type: u1
      doc: "Value of menu item 07-02-02 PROPORTIONAL of AUTO BEACON."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: auto_beacon_decay
      type: u1
      doc: "Value of menu item 07-02-03 DECAY of AUTO BEACON."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: auto_beacon_auto_low_speed
      type: u1
      doc: "Value of menu item 07-02-04 AUTO LOW SPEED of AUTO BEACON."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: auto_beacon_beacon_delay
      type: u1
      doc: "Value of menu item 07-02-05 BEACON DELAY of AUTO BEACON."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: auto_beacon_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the AUTO BEACON menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: smartbeac_smart_low_speed
      type: u1
      doc: "Value of menu item 07-03-01 SMART LOW SPEED of SmartBeac.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: smartbeac_smart_high_speed
      type: u1
      doc: "Value of menu item 07-03-02 SMART HIGH SPEED of SmartBeac.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: smartbeac_smart_slow_rate
      type: u1
      doc: "Value of menu item 07-03-03 SMART SLOW RATE of SmartBeac.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: smartbeac_smart_fast_rate
      type: u1
      doc: "Value of menu item 07-03-04 SMART FAST RATE of SmartBeac.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: smartbeac_smart_turn_angle
      type: u1
      doc: "Value of menu item 07-03-05 SMART TURN ANGLE of SmartBeac.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: smartbeac_smart_turn_slope
      type: u1
      doc: "Value of menu item 07-03-06 SMART TURN SLOPE of SmartBeac.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: smartbeac_smart_turn_time
      type: u1
      doc: "Value of menu item 07-03-07 SMART TURN TIME of SmartBeac.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: smart_beacon_profiles23
      type: u1
      repeat: expr
      repeat-expr: 14
      doc: "Fourteen bytes that look like the second and third smart beaconing profile; not sent by the vendor program."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: smart_beacon_counters
      type: u1
      repeat: expr
      repeat-expr: 2
      doc: "Two-byte counter at the end of the SmartBeac. menu group; kept by the radio, not interpreted."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: beacon_text_status_text_select
      type: u1
      doc: "Value of menu item 07-04-01 STATUS TEXT SELECT of BEACON TEXT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_text_tx_rate
      type: u1
      doc: "Value of menu item 07-04-02 TX RATE of BEACON TEXT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_text_beacon_frequency
      type: u1
      doc: "Value of menu item 07-04-03 BEACON FREQUENCY of BEACON TEXT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_text_status_text1
      size: 60
      doc: "Value of menu item 07-04-04 STATUS TEXT1 of BEACON TEXT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_text_status_text2
      size: 60
      doc: "Value of menu item 07-04-05 STATUS TEXT2 of BEACON TEXT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_text_status_text3
      size: 60
      doc: "Value of menu item 07-04-06 STATUS TEXT3 of BEACON TEXT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_text_status_text4
      size: 60
      doc: "Value of menu item 07-04-07 STATUS TEXT4 of BEACON TEXT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: beacon_text_status_text5
      size: 60
      doc: "Value of menu item 07-04-08 STATUS TEXT5 of BEACON TEXT."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_340
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
  menu_aprs_fil:
    doc: "Menu group 08 (APRS FILTER): station list, popup, ringer and message group items."
    seq:
    - id: unknown_0
      size: 14
      doc: "14 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: station_list_mic_e
      type: u1
      doc: "Value of menu item 08-02-01 Mic-E of STATION LIST."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: station_list_position
      type: u1
      doc: "Value of menu item 08-02-02 POSITION of STATION LIST."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: station_list_weather
      type: u1
      doc: "Value of menu item 08-02-03 WEATHER of STATION LIST."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: station_list_object
      type: u1
      doc: "Value of menu item 08-02-04 OBJECT of STATION LIST."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: station_list_item
      type: u1
      doc: "Value of menu item 08-02-05 ITEM of STATION LIST."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: station_list_status
      type: u1
      doc: "Value of menu item 08-02-06 STATUS of STATION LIST."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: station_list_other
      type: u1
      doc: "Value of menu item 08-02-07 OTHER of STATION LIST."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: station_list_altnet
      type: u1
      doc: "Value of menu item 08-02-08 ALTNET of STATION LIST."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_22
      size: 4
      doc: "4 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: popup_beacon
      type: u1
      doc: "Value of menu item 08-03-01 BEACON of POPUP."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: popup_message
      type: u1
      doc: "Value of menu item 08-03-02 MESSAGE of POPUP."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: popup_my_packet
      type: u1
      doc: "Value of menu item 08-03-03 MY PACKET of POPUP."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_29
      size: 12
      doc: "12 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: ringer_tx_beacon
      type: u1
      doc: "Value of menu item 08-04-01 TX BEACON of RINGER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: ringer_rx_beacon
      type: u1
      doc: "Value of menu item 08-04-02 RX BEACON of RINGER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: ringer_tx_message
      type: u1
      doc: "Value of menu item 08-04-03 TX MESSAGE of RINGER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: ringer_rx_message
      type: u1
      doc: "Value of menu item 08-04-04 RX MESSAGE of RINGER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_45
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: ringer_my_packet
      type: u1
      doc: "Value of menu item 08-04-07 MY PACKET of RINGER."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_48
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: aprs_filter_call_list
      size: 7
      repeat: expr
      repeat-expr: 8
      doc: "Eight call sign texts of seven characters in the APRS filter area; not sent by the vendor program."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: unknown_106
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: msg_fil_message_group1
      size: 9
      doc: "Value of menu item 08-06-01 MESSAGE GROUP1 of MSG FIL.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_fil_message_group2
      size: 9
      doc: "Value of menu item 08-06-02 MESSAGE GROUP2 of MSG FIL.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_fil_message_group3
      size: 9
      doc: "Value of menu item 08-06-03 MESSAGE GROUP3 of MSG FIL.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_fil_message_group4
      size: 9
      doc: "Value of menu item 08-06-04 MESSAGE GROUP4 of MSG FIL.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_fil_message_group5
      size: 9
      doc: "Value of menu item 08-06-05 MESSAGE GROUP5 of MSG FIL.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_fil_message_group6
      size: 9
      doc: "Value of menu item 08-06-06 MESSAGE GROUP6 of MSG FIL.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_fil_bulletin_1
      size: 9
      doc: "Value of menu item 08-06-07 BULLETIN 1 of MSG FIL.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_fil_bulletin_2
      size: 9
      doc: "Value of menu item 08-06-08 BULLETIN 2 of MSG FIL.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: msg_fil_bulletin_3
      size: 9
      doc: "Value of menu item 08-06-09 BULLETIN 3 of MSG FIL.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_189
      size: 10
      doc: "10 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
  preset:
    doc: "Five presets of 29 bytes (12-byte name and 15 setting bytes, all menu items, plus 2 spare bytes) and one trailing byte."
    seq:
    - id: preset0_name
      size: 12
      doc: "Value of menu item 09-01-01 PRESET NAME of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_cat_1_rate
      type: u1
      doc: "Value of menu item 09-01-02 CAT-1 RATE of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_cat_1_time_out_timer
      type: u1
      doc: "Value of menu item 09-01-03 CAT-1 TIME OUT TIMER of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_cat_1_cat_3_stop_bit
      type: u1
      doc: "Value of menu item 09-01-04 CAT-1 CAT-3 STOP BIT of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_agc_fast_delay
      type: u1
      doc: "Value of menu item 09-01-05 AGC FAST DELAY of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_agc_mid_delay
      type: u1
      doc: "Value of menu item 09-01-06 AGC MID DELAY of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_agc_slow_delay
      type: u1
      doc: "Value of menu item 09-01-07 AGC SLOW DELAY of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_lcut_freq
      type: u1
      doc: "Value of menu item 09-01-08 LCUT FREQ of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_lcut_slope
      type: u1
      doc: "Value of menu item 09-01-09 LCUT SLOPE of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_hcut_freq
      type: u1
      doc: "Value of menu item 09-01-10 HCUT FREQ of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_hcut_slope
      type: u1
      doc: "Value of menu item 09-01-11 HCUT SLOPE of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_usb_out_level
      type: u1
      doc: "Value of menu item 09-01-12 USB OUT LEVEL of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_tx_bpf_sel
      type: u1
      doc: "Value of menu item 09-01-13 TX BPF SEL of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_mod_source
      type: u1
      doc: "Value of menu item 09-01-14 MOD SOURCE of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_usb_mod_gain
      type: u1
      doc: "Value of menu item 09-01-15 USB MOD GAIN of PRESET1."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset0_rptt_select
      type: u1
      doc: "Value of menu item 09-01-16 RPTT SELECT of PRESET1."
      -evidence: C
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
      doc: "Value of menu item 09-02-01 PRESET NAME of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_cat_1_rate
      type: u1
      doc: "Value of menu item 09-02-02 CAT-1 RATE of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_cat_1_time_out_timer
      type: u1
      doc: "Value of menu item 09-02-03 CAT-1 TIME OUT TIMER of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_cat_1_cat_3_stop_bit
      type: u1
      doc: "Value of menu item 09-02-04 CAT-1 CAT-3 STOP BIT of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_agc_fast_delay
      type: u1
      doc: "Value of menu item 09-02-05 AGC FAST DELAY of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_agc_mid_delay
      type: u1
      doc: "Value of menu item 09-02-06 AGC MID DELAY of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_agc_slow_delay
      type: u1
      doc: "Value of menu item 09-02-07 AGC SLOW DELAY of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_lcut_freq
      type: u1
      doc: "Value of menu item 09-02-08 LCUT FREQ of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_lcut_slope
      type: u1
      doc: "Value of menu item 09-02-09 LCUT SLOPE of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_hcut_freq
      type: u1
      doc: "Value of menu item 09-02-10 HCUT FREQ of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_hcut_slope
      type: u1
      doc: "Value of menu item 09-02-11 HCUT SLOPE of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_usb_out_level
      type: u1
      doc: "Value of menu item 09-02-12 USB OUT LEVEL of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_tx_bpf_sel
      type: u1
      doc: "Value of menu item 09-02-13 TX BPF SEL of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_mod_source
      type: u1
      doc: "Value of menu item 09-02-14 MOD SOURCE of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_usb_mod_gain
      type: u1
      doc: "Value of menu item 09-02-15 USB MOD GAIN of PRESET2."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset1_rptt_select
      type: u1
      doc: "Value of menu item 09-02-16 RPTT SELECT of PRESET2."
      -evidence: C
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
      doc: "Value of menu item 09-03-01 PRESET NAME of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_cat_1_rate
      type: u1
      doc: "Value of menu item 09-03-02 CAT-1 RATE of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_cat_1_time_out_timer
      type: u1
      doc: "Value of menu item 09-03-03 CAT-1 TIME OUT TIMER of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_cat_1_cat_3_stop_bit
      type: u1
      doc: "Value of menu item 09-03-04 CAT-1 CAT-3 STOP BIT of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_agc_fast_delay
      type: u1
      doc: "Value of menu item 09-03-05 AGC FAST DELAY of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_agc_mid_delay
      type: u1
      doc: "Value of menu item 09-03-06 AGC MID DELAY of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_agc_slow_delay
      type: u1
      doc: "Value of menu item 09-03-07 AGC SLOW DELAY of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_lcut_freq
      type: u1
      doc: "Value of menu item 09-03-08 LCUT FREQ of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_lcut_slope
      type: u1
      doc: "Value of menu item 09-03-09 LCUT SLOPE of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_hcut_freq
      type: u1
      doc: "Value of menu item 09-03-10 HCUT FREQ of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_hcut_slope
      type: u1
      doc: "Value of menu item 09-03-11 HCUT SLOPE of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_usb_out_level
      type: u1
      doc: "Value of menu item 09-03-12 USB OUT LEVEL of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_tx_bpf_sel
      type: u1
      doc: "Value of menu item 09-03-13 TX BPF SEL of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_mod_source
      type: u1
      doc: "Value of menu item 09-03-14 MOD SOURCE of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_usb_mod_gain
      type: u1
      doc: "Value of menu item 09-03-15 USB MOD GAIN of PRESET3."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset2_rptt_select
      type: u1
      doc: "Value of menu item 09-03-16 RPTT SELECT of PRESET3."
      -evidence: C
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
      doc: "Value of menu item 09-04-01 PRESET NAME of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_cat_1_rate
      type: u1
      doc: "Value of menu item 09-04-02 CAT-1 RATE of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_cat_1_time_out_timer
      type: u1
      doc: "Value of menu item 09-04-03 CAT-1 TIME OUT TIMER of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_cat_1_cat_3_stop_bit
      type: u1
      doc: "Value of menu item 09-04-04 CAT-1 CAT-3 STOP BIT of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_agc_fast_delay
      type: u1
      doc: "Value of menu item 09-04-05 AGC FAST DELAY of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_agc_mid_delay
      type: u1
      doc: "Value of menu item 09-04-06 AGC MID DELAY of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_agc_slow_delay
      type: u1
      doc: "Value of menu item 09-04-07 AGC SLOW DELAY of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_lcut_freq
      type: u1
      doc: "Value of menu item 09-04-08 LCUT FREQ of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_lcut_slope
      type: u1
      doc: "Value of menu item 09-04-09 LCUT SLOPE of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_hcut_freq
      type: u1
      doc: "Value of menu item 09-04-10 HCUT FREQ of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_hcut_slope
      type: u1
      doc: "Value of menu item 09-04-11 HCUT SLOPE of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_usb_out_level
      type: u1
      doc: "Value of menu item 09-04-12 USB OUT LEVEL of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_tx_bpf_sel
      type: u1
      doc: "Value of menu item 09-04-13 TX BPF SEL of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_mod_source
      type: u1
      doc: "Value of menu item 09-04-14 MOD SOURCE of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_usb_mod_gain
      type: u1
      doc: "Value of menu item 09-04-15 USB MOD GAIN of PRESET4."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset3_rptt_select
      type: u1
      doc: "Value of menu item 09-04-16 RPTT SELECT of PRESET4."
      -evidence: C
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
      doc: "Value of menu item 09-05-01 PRESET NAME of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_cat_1_rate
      type: u1
      doc: "Value of menu item 09-05-02 CAT-1 RATE of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_cat_1_time_out_timer
      type: u1
      doc: "Value of menu item 09-05-03 CAT-1 TIME OUT TIMER of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_cat_1_cat_3_stop_bit
      type: u1
      doc: "Value of menu item 09-05-04 CAT-1 CAT-3 STOP BIT of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_agc_fast_delay
      type: u1
      doc: "Value of menu item 09-05-05 AGC FAST DELAY of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_agc_mid_delay
      type: u1
      doc: "Value of menu item 09-05-06 AGC MID DELAY of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_agc_slow_delay
      type: u1
      doc: "Value of menu item 09-05-07 AGC SLOW DELAY of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_lcut_freq
      type: u1
      doc: "Value of menu item 09-05-08 LCUT FREQ of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_lcut_slope
      type: u1
      doc: "Value of menu item 09-05-09 LCUT SLOPE of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_hcut_freq
      type: u1
      doc: "Value of menu item 09-05-10 HCUT FREQ of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_hcut_slope
      type: u1
      doc: "Value of menu item 09-05-11 HCUT SLOPE of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_usb_out_level
      type: u1
      doc: "Value of menu item 09-05-12 USB OUT LEVEL of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_tx_bpf_sel
      type: u1
      doc: "Value of menu item 09-05-13 TX BPF SEL of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_mod_source
      type: u1
      doc: "Value of menu item 09-05-14 MOD SOURCE of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_usb_mod_gain
      type: u1
      doc: "Value of menu item 09-05-15 USB MOD GAIN of PRESET5."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: preset4_rptt_select
      type: u1
      doc: "Value of menu item 09-05-16 RPTT SELECT of PRESET5."
      -evidence: C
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
  function:
    doc: "Scope, microphone, VOX, transmit power, keyer and page settings; some are sent with their own CAT commands."
    seq:
    - id: d_level
      type: u1
      repeat: expr
      repeat-expr: 36
      doc: "36 bytes, 50 in factory-template files and 72 to 108 in a radio read; probably the scope level per band and mode."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: d_peak
      type: u1
      doc: "Stored value of the scope peak setting that RT sends with the SS command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: d_marker
      type: u1
      doc: "Stored value of the scope marker setting that RT sends with the SS command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: d_scope_color
      type: u1
      doc: "Stored value of the scope color setting that RT sends with the SS command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: d_frequency_color
      type: u1
      doc: "Frequency display colour, matched by name only."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: d_contrast
      type: u1
      doc: "Stored value of the lcd contrast setting that RT sends with the DA command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: dimmer
      type: u1
      doc: "Stored value of the lcd dimmer setting that RT sends with the DA command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: scope_display
      type: u1
      doc: "Scope display setting named by the vendor program; it changed in a radio session without a write."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: d_mode
      type: u1
      doc: "Stored value of the scope mode setting that RT sends with the SS command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_44
      size: 2
      doc: "2 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: multi_scope
      type: u1
      doc: "Multi-scope setting named by the vendor program."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_47
      size: 5
      doc: "5 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: scope_span
      type: u1
      repeat: expr
      repeat-expr: 17
      doc: "Seventeen span codes; the vendor program sends only the first with SS05, the current band span is presumably another slot."
      -evidence: E
      -source: [vendor-program, vendor-file]
    - id: scope_span_b
      type: u1
      repeat: expr
      repeat-expr: 18
      doc: "Eighteen span codes that equal the factory table in the radio read."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: scope_speed
      type: u1
      doc: "Stored value of the scope speed setting that RT sends with the SS command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vox_enable
      type: u1
      doc: "Stored value of the vox setting that RT sends with the VX command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: mic_gain_ssb
      type: u1
      doc: "Microphone gain for SSB; named by the vendor program, not sent."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mic_gain_data
      type: u1
      doc: "Microphone gain for DATA; named by the vendor program, not sent."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mic_gain_am
      type: u1
      doc: "Microphone gain for AM; named by the vendor program, not sent."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mic_gain_vhfuhf
      type: u1
      doc: "Microphone gain for VHF and UHF; named by the vendor program, not sent."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: mic_equalizer_enable
      type: u1
      doc: "Stored value of the parametric mic equalizer setting that RT sends with the PR command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: proc_level
      type: u1
      doc: "Stored value of the processor level setting that RT sends with the PL command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: amc_level
      type: u1
      doc: "Stored value of the amc output level setting that RT sends with the AO command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vox_gain
      type: u1
      doc: "Stored value of the vox gain setting that RT sends with the VG command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vox_delay
      type: u1
      doc: "Stored value of the vox delay setting that RT sends with the VD command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_98
      size: 1
      doc: "1 byte of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: tx_power_hf
      type: u1
      doc: "Transmit power for HF; mirrors a MAX POWER menu row."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: tx_power6_m
      type: u1
      doc: "Transmit power for 50 MHz; mirrors a MAX POWER menu row."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_101
      size: 1
      doc: "1 byte of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: tx_power_vhf
      type: u1
      doc: "Transmit power for 144 MHz; mirrors a MAX POWER menu row."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: tx_power_uhf
      type: u1
      doc: "Transmit power for 430 MHz; mirrors a MAX POWER menu row."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: tx_power_amhf
      type: u1
      doc: "Transmit power for AM on HF and 50 MHz; mirrors a MAX POWER menu row."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_105
      size: 1
      doc: "1 byte of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: tx_power_am
      type: u1
      doc: "Transmit power for AM on VHF and UHF; mirrors a MAX POWER menu row."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: tx_power_hf_optima
      type: u1
      doc: "Transmit power for HF in the second power profile."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: tx_power6_m_optima
      type: u1
      doc: "Transmit power for 50 MHz in the second power profile."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_109
      size: 1
      doc: "1 byte of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: tx_power_vhf_optima
      type: u1
      doc: "Transmit power for 144 MHz in the second power profile."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: tx_power_uhf_optima
      type: u1
      doc: "Transmit power for 430 MHz in the second power profile."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: tx_power_amhf_optima
      type: u1
      doc: "Transmit power for AM on HF and 50 MHz in the second power profile."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_113
      size: 1
      doc: "1 byte of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: tx_power_am_optima
      type: u1
      doc: "Transmit power for AM on VHF and UHF in the second power profile."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: moni_level
      type: u1
      doc: "Monitor level named by the vendor program, not sent."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: unknown_116
      size: 5
      doc: "5 bytes of the block that the vendor program does not name; the content varies between radio reads."
      -evidence: E
      -source: [vendor-file]
    - id: keyer_on
      type: u1
      doc: "Stored value of the keyer setting that RT sends with the KR command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cw_speed
      type: u1
      doc: "Stored value of the key speed setting that RT sends with the KS command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: cw_pitch
      type: u1
      doc: "Stored value of the key pitch setting that RT sends with the KP command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: break_in_delay
      type: u1
      doc: "Stored value of the break-in delay setting that RT sends with the SD command."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: vhf_amp
      type: u1
      doc: "VHF amplifier setting named by the vendor program, not sent."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: uhf_amp
      type: u1
      doc: "UHF amplifier setting named by the vendor program, not sent."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: page_ssb
      type: u1
      doc: "Page selector named by the vendor program; it changed between radio reads."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
    - id: page_pointer1
      type: u1
      doc: "Page pointer named by the vendor program; it changes when the owner moves through the menu."
      -evidence: "?"
      -source: [vendor-program, vendor-file]
  add:
    doc: "Additional settings; the first byte is the APRS emergency beacon item."
    seq:
    - id: beacon_set_emergency_beacon
      type: u1
      doc: "Value of menu item 07-01-06 EMERGENCY BEACON of BEACON SET.."
      -evidence: C
      -source: [vendor-program, vendor-file]
    - id: unknown_1
      size: 127
      doc: "127 bytes of the block that the vendor program does not name; the content varies between radio reads."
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
