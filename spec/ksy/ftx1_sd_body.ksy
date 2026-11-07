meta:
  id: ftx1_sd_body
  title: FTX-1 microSD file body (decoded; header and copies of radio image regions)
  endian: le
  imports:
    - ftx1_image
doc: |
  The body of a MEM LIST or MENU file after the additive key of ftx1_sd.ksy has been removed:
  101,016 bytes, a 16-byte header (type word, version word, eight reserved bytes) and a
  101,000-byte payload that is a copy of regions of the 129,011-byte radio image (format
  ftx1_image, layout new). The type word selects the payload: 0 MemList, 1 Menu.
  MemList: MEM-CH INFO, HOME and PMG (image 0x2079-0x2C3C), the 999 Normal and 100 PMS memory
  channel records (image 0x70D6-0x1EEE8) and 177 zero bytes. The 5 MHz, emergency and weather
  channel records are not in the file, only their bits in the MEM-CH INFO bitmaps.
  Menu: the radio's model word (2 bytes), the image blocks QMB to ADD (image 0x2C3D-0x3C9D) and a
  96,805-byte left-over buffer that is not menu data. Which body offset holds which image
  block is `copy_of` of the regions in spec/dictionary/fields.json; the copies are byte for
  byte the image blocks, so the types of ftx1_image apply unchanged.
seq:
  - id: header
    type: header_t
    size: 16
    doc: "Body header: type word, version word, eight reserved bytes."
    -evidence: C
    -source: [radio]
  - id: payload
    size-eos: true
    type:
      switch-on: header.body_type
      cases:
        0: memlist_payload
        1: menu_payload
    doc: "The 101,000-byte payload; its layout depends on the type word."
    -evidence: C
    -source: [radio]
types:
  header_t:
    doc: "Body header."
    seq:
      - id: body_type
        type: u4
        doc: "Kind of the file: 0 MemList, 1 Menu; the radio refuses a file whose type is not the list being loaded."
        -evidence: C
        -source: [radio]
      - id: version
        type: u4
        doc: "Body version, 80 (0x50) in every file seen; the radio compares it with its own state byte on loading."
        -evidence: C
        -source: [radio]
      - id: reserved
        size: 8
        doc: "Eight bytes that are zero in every file seen."
        -evidence: E
        -source: [radio]
  memlist_payload:
    doc: "MEM LIST payload: image regions MEM-CH INFO, HOME, PMG, then the memory channel slots 0 to 1098."
    seq:
      - id: mem_ch_info
        type: ftx1_image::mem_ch_info
        size: 2119
        doc: "Copy of the image block MEM-CH INFO (image 0x2079): channel numbers and the fifteen slot bitmaps."
        -evidence: E
        -source: [radio]
      - id: home
        type: ftx1_image::channel_record
        repeat: expr
        repeat-expr: 5
        doc: "Copy of the image block HOME (image 0x28C0): five HOME records."
        -evidence: E
        -source: [radio]
      - id: pmg
        type: ftx1_image::pmg
        size: 448
        doc: "Copy of the image block PMG (image 0x2A7D): group header bytes and five records."
        -evidence: E
        -source: [radio]
      - id: normal
        type: ftx1_image::channel_record
        repeat: expr
        repeat-expr: 999
        doc: "Copy of the Normal memory channels 1 to 999 (image 0x70D6, slots 0 to 998)."
        -evidence: E
        -source: [radio]
      - id: pms
        type: ftx1_image::channel_record
        repeat: expr
        repeat-expr: 100
        doc: "Copy of the PMS limit pairs L1/U1 to L50/U50 (image 0x1CC25, slots 999 to 1098)."
        -evidence: E
        -source: [radio]
      - id: pad
        size: 177
        doc: "Zero bytes after the last PMS record; the rest of the payload buffer, not channel data."
        -evidence: E
        -source: [radio]
  menu_payload:
    doc: "MENU payload: the model word, the image blocks QMB to ADD, then the left-over buffer."
    seq:
      - id: prefix
        size: 2
        doc: "The radio's model word (image 0x109 high byte, 0x10A low byte), little-endian: 83 a9 in every file seen. See dictionary ftx1_sd_body assembly.menu.prefix."
        -evidence: C
        -source: [radio]
      - id: qmb
        type: ftx1_image::qmb
        size: 892
        doc: "Copy of the image block: Quick memory bank: two header bytes and ten channel records."
        -evidence: E
        -source: [radio]
      - id: text
        type: ftx1_image::text_messages
        size: 1015
        doc: "Copy of the image block: CW keyer text messages and reserved bytes."
        -evidence: E
        -source: [radio]
      - id: tuner
        size: 402
        doc: "Copy of the image block: Built-in tuner data, zero in every file seen."
        -evidence: E
        -source: [radio]
      - id: menu_radio
        type: ftx1_image::menu_radio
        size: 279
        doc: "Copy of the image block: Menu group RADIO values."
        -evidence: E
        -source: [radio]
      - id: menu_cw
        type: ftx1_image::menu_cw
        size: 34
        doc: "Copy of the image block: Menu group CW values."
        -evidence: E
        -source: [radio]
      - id: menu_operation
        type: ftx1_image::menu_operation
        size: 108
        doc: "Copy of the image block: Menu group OPERATION values."
        -evidence: E
        -source: [radio]
      - id: menu_display
        type: ftx1_image::menu_display
        size: 43
        doc: "Copy of the image block: Menu group DISPLAY values."
        -evidence: E
        -source: [radio]
      - id: menu_extention
        type: ftx1_image::menu_extention
        size: 49
        doc: "Copy of the image block: Menu group EXTENTION values."
        -evidence: E
        -source: [radio]
      - id: menu_aprs
        type: ftx1_image::menu_aprs
        size: 414
        doc: "Copy of the image block: Menu group APRS values."
        -evidence: E
        -source: [radio]
      - id: menu_aprs_bcn
        type: ftx1_image::menu_aprs_bcn
        size: 342
        doc: "Copy of the image block: Menu group APRS beacon values."
        -evidence: E
        -source: [radio]
      - id: menu_aprs_fil
        type: ftx1_image::menu_aprs_fil
        size: 199
        doc: "Copy of the image block: Menu group APRS filter values."
        -evidence: E
        -source: [radio]
      - id: preset
        type: ftx1_image::preset
        size: 146
        doc: "Copy of the image block: Five presets of 29 bytes each plus one trailing byte."
        -evidence: E
        -source: [radio]
      - id: function
        type: ftx1_image::function
        size: 129
        doc: "Copy of the image block: Function, scope, mic, VOX and CW settings."
        -evidence: E
        -source: [radio]
      - id: band_select
        size: 13
        doc: "Copy of the image block: Band select bytes."
        -evidence: E
        -source: [radio]
      - id: add
        type: ftx1_image::add
        size: 128
        doc: "Copy of the image block: Additional settings, including the APRS emergency beacon flag."
        -evidence: E
        -source: [radio]
      - id: tail
        size-eos: true
        doc: "Left-over buffer, 96,805 bytes: whatever the radio's transfer buffer held beyond the menu data, usually the MemList body of the last MEM LIST SAVE. Not menu data; kept verbatim."
        -evidence: E
        -source: [radio]
    instances:
      length_field:
        pos: 0xFEE
        type: u4be
        doc: "The length field MENU SAVE writes over the ADD copy (body offset 0xFFE, payload offset 0xFEE): 0x1063 on current firmware. Not image data; see dictionary ftx1_sd_body assembly.menu.length_field."
        -evidence: C
        -source: [radio]
