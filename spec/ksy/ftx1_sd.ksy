meta:
  id: ftx1_sd
  title: FTX-1 microSD file container (MEM LIST and MENU saves)
  file-extension: dat
  endian: le
  encoding: ASCII
doc: |
  The files the FTX-1 writes to its microSD card with MEM LIST SAVE and MENU SAVE
  (MemList/YYYY_MM_DD_NN.dat and Menu/YYYY_MM_DD_NN.dat) and reads back with the matching LOAD.
  Both kinds are 101,592 bytes: a 576-byte ASCII banner (nine lines of 62 characters plus CR LF;
  the ninth line names the kind, the version and the checksum) and a 101,016-byte body.
  The body is obfuscated with an additive repeating key and protected by a CRC-32 stored in the
  banner. Kaitai Struct has no additive-key process and no CRC, so this file stops at the
  obfuscated bytes; the key, the checksum definition and the banner template are data in
  spec/dictionary/fields.json (format ftx1_sd, `codec`). A reader applies the key to `body`
  and parses the result with ftx1_sd_body.ksy. The kind (MemList or Menu) is the banner name
  and, equally, the first word of the decoded body.
seq:
  - id: banner
    type: banner
    size: 576
    doc: "Banner: eight blank lines and the line 'NAME  VERSION  CHECKSUM', every line padded with spaces to 62 characters and ended by CR LF."
    -evidence: C
    -source: [radio]
  - id: body
    size-eos: true
    doc: "The obfuscated body, 101,016 bytes; plain[i] = (body[i] - key[i mod 43]) mod 256, see dictionary ftx1_sd codec.obfuscation. The CRC-32 over these bytes is in the banner, see dictionary ftx1_sd codec.checksum."
    -evidence: C
    -source: [radio]
types:
  banner:
    doc: "The 576-byte banner. Line 9 has the shape '{name}  {version}  {checksum}' followed by spaces; see dictionary ftx1_sd codec.banner."
    seq:
      - id: blank_lines
        type: str
        size: 512
        doc: "Lines 1 to 8: 62 spaces and CR LF each. The radio does not examine them."
        -evidence: E
        -source: [radio]
      - id: name
        type: str
        terminator: 0x20
        consume: false
        doc: "Kind name of line 9: MemList or Menu."
        -evidence: C
        -source: [radio]
      - id: sep1
        contents: "  "
        doc: "Two spaces between the name and the version."
        -evidence: C
        -source: [radio]
      - id: version
        type: str
        terminator: 0x20
        consume: false
        doc: "File version as decimal digits; 80 in every file seen."
        -evidence: C
        -source: [radio]
      - id: sep2
        contents: "  "
        doc: "Two spaces between the version and the checksum."
        -evidence: C
        -source: [radio]
      - id: checksum
        type: str
        size: 8
        doc: "CRC-32 of the obfuscated body followed by four constant bytes, as eight upper-case hexadecimal digits; see dictionary ftx1_sd codec.checksum."
        -evidence: C
        -source: [radio]
      - id: padding
        type: str
        size: 62 - name.length - version.length - 12
        doc: "Spaces up to the line width of 62 characters (the line is 'name + 2 + version + 2 + 8' characters long before the padding)."
        -evidence: C
        -source: [radio]
      - id: crlf
        contents: [13, 10]
        doc: "End of line 9."
        -evidence: C
        -source: [radio]
