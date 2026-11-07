meta:
  id: ft3185_wire
  title: FT-3185 clone stream (the frames the radio sends in a read, as saved in a file)
  endian: be
  encoding: ASCII
doc: |
  The FT-3185 radio image travels over the radio's own USB serial port as a stream of short
  frames. This file describes the radio-to-host stream of a read as it is saved in a file: the
  start frame `53 03 00 56`, a run of data frames `54 L AH AL data[L-3] ck` and the end frame
  `45 01 46`. The host's acknowledgements (`06 01 07`) are not part of a saved stream.
  Every frame ends with a checksum: the low 8 bits of the sum of the earlier bytes of the frame.
  Kaitai Struct has no sum over bytes, so each data frame re-reads its own bytes once with a
  running sum (`sum_byte`) and exposes the outcome as `valid`; a corrupted frame still parses
  and reports `valid == false`.
  The data frames carry the radio image by address (big endian offset into the 6,356-byte
  image); image bytes 0x10-0x2F are never sent. Reassembling the image from the frames is
  data, not layout: see dictionary fields.json format ft3185_wire (`assembly`).
  The write direction (radio request `52 04 AH AL n ck`, host data `52 n+3 AH AL data ck`, host
  acknowledgement `06 01 07`) never occurs in a saved stream; its frame layouts are given as
  separate root-level types (`request_frame`, `host_data_frame`, `host_ack`) for the protocol
  specification to reference.
seq:
  - id: start
    type: start_frame
    doc: "The start frame, the first four bytes of the stream."
    -evidence: C
    -source: [vendor-program, radio]
  - id: frames
    type: frame
    repeat: until
    repeat-until: _.kind == 0x45 or _io.eof
    doc: "Data frames followed by the end frame; the run stops after the end frame (or at the end of the file, for a stream whose end frame is missing)."
    -evidence: C
    -source: [vendor-program, radio]
types:
  start_frame:
    doc: "Start frame, radio to host: 53 03 00 56. It is fixed and carries no image data; its last byte is the checksum of the first three."
    seq:
      - id: magic
        contents: [0x53, 0x03, 0x00, 0x56]
        doc: "The four fixed bytes 53 03 00 56 (0x53 + 0x03 + 0x00 = 0x56)."
        -evidence: C
        -source: [vendor-program, radio]
  frame:
    doc: "One frame of the run: the first byte says which kind it is (0x54 data, 0x45 end)."
    seq:
      - id: kind
        type: u1
        doc: "Frame kind: 0x54 'T' data frame, 0x45 'E' end frame. Any other value is not a frame of a read stream."
        -evidence: C
        -source: [vendor-program, radio]
      - id: body
        type:
          switch-on: kind
          cases:
            0x54: data_frame(kind)
            0x45: end_body
            _: unknown_body
        doc: "The rest of the frame, by kind."
        -evidence: C
        -source: [vendor-program, radio]
    instances:
      valid:
        value: 'kind == 0x54 ? body.as<data_frame>.valid : (kind == 0x45 ? body.as<end_body>.valid : false)'
        doc: "True when the frame is well formed: a data frame with the right checksum, or the fixed end frame."
        -evidence: C
        -source: [vendor-program, radio]
  data_frame:
    doc: "The part of a data frame after its first byte: L AH AL data[L-3] ck. Used for the radio's data frame (first byte 0x54) and for the host's data frame of a write (first byte 0x52); the first byte is part of the checksum."
    params:
      - id: opcode
        type: u1
        doc: "The first byte of the frame (0x54 or 0x52), already read by the caller."
    seq:
      - id: length
        type: u1
        doc: "L: the number of bytes after the first byte, without the checksum, i.e. data length + 3 (L = 0x23 for 32 data bytes). The frame is L + 2 bytes long."
        -evidence: C
        -source: [vendor-program, radio]
      - id: address
        type: u2
        doc: "AH AL: the offset of the first data byte in the radio image, big endian."
        -evidence: C
        -source: [vendor-program, radio]
      - id: data
        type: data_bytes(seed, length - 3)
        size: length - 3
        doc: "The L - 3 image bytes at address (at most 32 in every stream seen), with the running checksum over them."
        -evidence: E
        -source: [radio, capture]
      - id: checksum
        type: u1
        doc: "Low 8 bits of the sum of all earlier bytes of the frame (opcode, L, AH, AL and the data)."
        -evidence: C
        -source: [vendor-program, radio]
    instances:
      seed:
        value: '(opcode + length + (address >> 8) + (address & 255)) & 255'
        doc: "The sum of the bytes before the data (opcode, L, AH, AL), modulo 256."
        -evidence: C
        -source: [vendor-program, radio]
      expected_checksum:
        value: data.total
        doc: "The checksum the frame should carry: the sum of all bytes before the checksum byte, modulo 256."
        -evidence: C
        -source: [vendor-program, radio]
      valid:
        value: 'length >= 3 and checksum == expected_checksum'
        doc: "True when the length byte is at least 3 and the checksum byte equals the sum of the earlier bytes of the frame."
        -evidence: C
        -source: [vendor-program, radio]
  data_bytes:
    doc: "The data bytes of a frame, read once as bytes and once more byte by byte to accumulate the checksum."
    params:
      - id: seed
        type: u1
        doc: "Sum (modulo 256) of the bytes of the frame before the data."
      - id: num_run
        type: s4
        doc: "Number of data bytes."
    seq:
      - id: bytes
        size-eos: true
        doc: "The data bytes."
        -evidence: C
        -source: [vendor-program, radio]
    instances:
      run:
        pos: 0
        type: 'sum_byte(_index == 0 ? seed : run[_index - 1].total)'
        repeat: expr
        repeat-expr: num_run
        doc: "The same bytes again, each with the running sum up to and including it."
        -evidence: C
        -source: [vendor-program, radio]
      total:
        value: 'num_run == 0 ? seed : run.last.total'
        doc: "Sum modulo 256 of the bytes of the frame up to and including the last data byte."
        -evidence: C
        -source: [vendor-program, radio]
  sum_byte:
    doc: "One data byte with the running checksum."
    params:
      - id: before
        type: u1
        doc: "Running sum (modulo 256) of the frame bytes before this byte."
    seq:
      - id: value
        type: u1
        doc: "The data byte."
        -evidence: C
        -source: [vendor-program, radio]
    instances:
      total:
        value: '(before + value) & 255'
        doc: "Running sum including this byte, modulo 256."
        -evidence: C
        -source: [vendor-program, radio]
  end_body:
    doc: "The part of the end frame after its first byte: 01 46. The end frame is 45 01 46; the last byte is the checksum of the first two (0x45 + 0x01 = 0x46)."
    seq:
      - id: length
        type: u1
        doc: "Always 1."
        -evidence: C
        -source: [vendor-program, radio]
      - id: checksum
        type: u1
        doc: "Always 0x46."
        -evidence: C
        -source: [vendor-program, radio]
    instances:
      valid:
        value: 'length == 1 and checksum == 0x46'
        doc: "True when the end frame is exactly 45 01 46."
        -evidence: C
        -source: [vendor-program, radio]
  unknown_body:
    doc: "Whatever follows a first byte that is not a frame kind of a read stream: the rest of the file."
    seq:
      - id: rest
        size-eos: true
        doc: "The remaining bytes, kept as they are."
        -evidence: '?'
        -source: [capture]
  request_frame:
    doc: "Write direction, radio to host: the radio asks for n image bytes at an address. 52 04 AH AL n ck (6 bytes). Same layout as a data frame with a one-byte payload. Never part of a saved stream."
    seq:
      - id: opcode
        type: u1
        doc: "0x52. The vendor program reads only bytes 2 to 4 and never looks at bytes 0 and 1."
        -evidence: E
        -source: [radio, vendor-program]
      - id: length
        type: u1
        doc: "Always 4 (three header bytes plus the one payload byte)."
        -evidence: E
        -source: [radio]
      - id: address
        type: u2
        doc: "AH AL: the image offset the radio wants, big endian."
        -evidence: C
        -source: [vendor-program, radio]
      - id: count
        type: u1
        doc: "n: the number of image bytes wanted (32, 16, 5, 7 or 24 in a write seen)."
        -evidence: E
        -source: [radio]
      - id: checksum
        type: u1
        doc: "Low 8 bits of the sum of the first five bytes."
        -evidence: E
        -source: [radio]
    instances:
      valid:
        value: 'opcode == 0x52 and length == 4 and checksum == ((opcode + length + (address >> 8) + (address & 255) + count) & 255)'
        doc: "True when opcode and length are as expected and the checksum is right."
        -evidence: E
        -source: [radio]
  host_data_frame:
    doc: "Write direction, host to radio: the answer to a request. 52 n+3 AH AL data[n] ck (n + 5 bytes): the requested address echoed, then n bytes of the image. Never part of a saved stream."
    seq:
      - id: opcode
        contents: [0x52]
        doc: "0x52."
        -evidence: E
        -source: [radio]
      - id: body
        type: data_frame(0x52)
        doc: "L = n + 3, the echoed address, the n image bytes and the checksum."
        -evidence: E
        -source: [radio]
  host_ack:
    doc: "The host's acknowledgement 06 01 07 after every frame of a read or a write; the third byte is the checksum of the first two (0x06 + 0x01 = 0x07). The only thing the host sends in a read. Never part of a saved stream."
    seq:
      - id: magic
        contents: [0x06, 0x01, 0x07]
        doc: "The three fixed bytes 06 01 07."
        -evidence: C
        -source: [vendor-program, radio]
