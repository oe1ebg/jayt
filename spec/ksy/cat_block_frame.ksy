meta:
  id: cat_block_frame
  title: FTX-1 keyed block frames (CAT-1, the programming port)
  endian: be
  encoding: ASCII
doc: |
  The binary frames the FTX-1 programming protocol uses next to its ASCII CAT commands: the block
  read `A0R`, the block write `A0W` with its acknowledgement, and the two system-information
  reads `A1` (memory usage) and `A2` (model code). One parse reads exactly one whole frame; the
  frame size (taken from the stream) selects the body:
    A0R request   41 30 52 K enc(addr:3, len:2) BCC 3B                     11 bytes
    A0R answer    41 30 52 K enc(addr:3, len:2, data[1024]) BCC 3B         1035 bytes
    A0W request   41 30 57 K enc(addr:3, len:2, data[1024]) BCC 3B         1035 bytes
    A0W answer    41 30 57 K enc(0x06) BCC 3B                                7 bytes
    A1 request    41 31 72 3B                                                4 bytes
    A1 answer     41 31 K enc(usage:3) BCC 3B                                8 bytes
    A2 request    41 32 73 3B                                                4 bytes
    A2 answer     41 32 K enc(model:6, mtx_ptn:2) BCC 3B                    13 bytes
  Every frame ends with the checksum BCC (the low 8 bits of the sum of every earlier byte of the
  frame, `;` excluded) and `;` (0x3B). The payload bytes after the key are "keyed": each is sent
  as (b + K) mod 256 where K is the key byte, in clear, after the command letters. Integers are
  big endian: the address has 3 bytes, the length 2, both keyed.
  Receivers read these frames by their fixed length, never by `;`, because the keyed payload may
  contain 0x3B.
  Kaitai Struct has no sum over a byte run and no per-byte arithmetic on a run, so the payload is
  kept as raw (keyed) bytes with `key` exposed. What Kaitai can compute is computed: the checksum
  (a repeated sub-type with a running total, as in ft3185_wire), the fixed header fields
  (address, length) and the A1/A2 answer fields by indexing single bytes, and the whole unkeyed
  data run (a repeated sub-type with one `plain` instance per byte). A corrupted frame still
  parses and reports `valid == false`; a frame must still be at least 4 bytes long.
  The rules a byte layout cannot state (keying, checksum, the key each program uses, the block
  size and address limits) are data: dictionary fields.json format cat_block_frame (`wire`).
seq:
  - id: frame
    type: frame
    doc: "The whole frame, read from the start of the stream; the type holds the layout, the checksum and the unkeyed views."
    -evidence: C
    -source: [vendor-program, capture]
types:
  frame:
    doc: "One whole frame: 'A', the command digit, the body, the checksum and the terminator."
    seq:
      - id: magic
        contents: [0x41]
        doc: "The command letter 'A' (0x41) that starts every binary frame."
        -evidence: C
        -source: [vendor-program, capture]
      - id: command
        type: u1
        doc: "The ASCII digit after the 'A': 0x30 '0' block frames (A0R, A0W), 0x31 '1' memory usage (A1), 0x32 '2' model code (A2). Selects the body."
        -evidence: C
        -source: [vendor-program, capture]
      - id: body
        size: _io.size - 4
        type:
          switch-on: command
          cases:
            0x30: block_body
            0x31: info_body(command)
            0x32: info_body(command)
            _: unknown_body
        doc: "Everything between the command digit and the checksum: its size is the frame size minus the four bytes 'A', digit, BCC and ';'."
        -evidence: C
        -source: [vendor-program, capture]
      - id: bcc
        type: u1
        doc: "The checksum BCC: low 8 bits of the sum of every earlier byte of the frame (command letters, kind letter, key and all keyed payload bytes), `;` excluded."
        -evidence: C
        -source: [vendor-program, capture]
      - id: terminator
        type: u1
        doc: "The frame terminator, always ';' (0x3B)."
        -evidence: C
        -source: [vendor-program, capture]
    instances:
      sum_run:
        pos: 0
        type: 'sum_byte(_index == 0 ? 0 : sum_run[_index - 1].total)'
        repeat: expr
        repeat-expr: _io.size - 2
        doc: "Every byte of the frame before the checksum, read again with the running sum up to and including it."
        -evidence: C
        -source: [vendor-program, capture]
      expected_bcc:
        value: 'sum_run.last.total'
        doc: "The checksum the frame should carry: the sum of every byte before BCC, modulo 256."
        -evidence: C
        -source: [vendor-program, capture]
      valid:
        value: 'bcc == expected_bcc and terminator == 0x3B'
        doc: "True when the checksum is right and the frame ends with ';'. The length rules of the block frames (1 <= len <= 1024, address range) are checked by the reader from the unkeyed header, not here."
        -evidence: C
        -source: [vendor-program, capture]
  sum_byte:
    doc: "One frame byte with the running checksum."
    params:
      - id: before
        type: u1
        doc: "Running sum (modulo 256) of the frame bytes before this byte."
    seq:
      - id: value
        type: u1
        doc: "The frame byte."
        -evidence: C
        -source: [vendor-program, capture]
    instances:
      total:
        value: '(before + value) & 255'
        doc: "Running sum including this byte, modulo 256."
        -evidence: C
        -source: [vendor-program, capture]
  keyed_byte:
    doc: "One keyed payload byte and the byte it stands for."
    params:
      - id: key
        type: u1
        doc: "The key byte K of the frame."
    seq:
      - id: keyed
        type: u1
        doc: "The byte as it is on the wire: (b + K) mod 256."
        -evidence: C
        -source: [vendor-program, capture]
    instances:
      plain:
        value: '(keyed - key) & 255'
        doc: "The unkeyed byte b = (keyed - K) mod 256."
        -evidence: C
        -source: [vendor-program, capture]
  block_body:
    doc: "Body of an A0 frame: the kind letter, the key and the keyed payload. 'R' (0x52) read, 'W' (0x57) write. Request or answer is told from the size: a read request has only the five header bytes, an answer or a write request has the 1024-byte data area after them (zero-padded before keying), a write acknowledgement has one keyed byte."
    seq:
      - id: kind
        type: u1
        doc: "The kind letter: 0x52 'R' block read, 0x57 'W' block write."
        -evidence: C
        -source: [vendor-program, capture]
      - id: key
        type: u1
        doc: "The key byte K, in clear. A reading host picks it (random for one program, fixed 0x30 for reads and 0xFF for writes in another); the radio picks its own in answers."
        -evidence: C
        -source: [vendor-program, capture]
      - id: keyed_address
        size: 3
        if: has_header
        doc: "The image offset of the first data byte, big endian, 3 bytes, each keyed."
        -evidence: C
        -source: [vendor-program, capture]
      - id: keyed_length
        size: 2
        if: has_header
        doc: "The number of valid data bytes (1 to 1024), big endian, 2 bytes, each keyed. An answer echoes the request's length even though its data area is always 1024 bytes."
        -evidence: C
        -source: [vendor-program, capture]
      - id: keyed_data
        size-eos: true
        doc: "The rest of the body, keyed: empty in a read request; the 1024-byte data area in an answer or a write request (bytes after `len` are zero before keying); the single acknowledgement byte (0x06 before keying) in a write acknowledgement."
        -evidence: C
        -source: [vendor-program, capture]
    instances:
      has_header:
        value: '_io.size >= 7'
        doc: "True when the body carries the address and length (a body of 7 or more bytes); a write acknowledgement (3 bytes) has none."
        -evidence: C
        -source: [vendor-program, capture]
      address:
        value: '(((keyed_address[0] - key) & 255) << 16) | (((keyed_address[1] - key) & 255) << 8) | ((keyed_address[2] - key) & 255)'
        if: has_header
        doc: "The unkeyed address (an offset into the radio image)."
        -evidence: C
        -source: [vendor-program, capture]
      length:
        value: '(((keyed_length[0] - key) & 255) << 8) | ((keyed_length[1] - key) & 255)'
        if: has_header
        doc: "The unkeyed length."
        -evidence: C
        -source: [vendor-program, capture]
      plain_data:
        pos: 7
        type: keyed_byte(key)
        repeat: expr
        repeat-expr: keyed_data.size
        if: has_header
        doc: "The data area byte by byte, with the unkeyed value of each (`plain`). Only the first `length` bytes are image data; the rest is zero padding."
        -evidence: C
        -source: [vendor-program, capture]
      ack:
        value: '(keyed_data[0] - key) & 255'
        if: not has_header and keyed_data.size >= 1
        doc: "The unkeyed acknowledgement byte of a write answer: 0x06."
        -evidence: C
        -source: [vendor-program, capture]
  info_body:
    doc: "Body of an A1 or A2 frame: empty in the request (the request is the four bytes 41 31 72 3B or 41 32 73 3B), the key and the keyed payload in the answer."
    params:
      - id: command
        type: u1
        doc: "The command digit of the frame: 0x31 A1, 0x32 A2."
    seq:
      - id: key
        type: u1
        if: is_answer
        doc: "The key byte K, in clear; chosen by the radio."
        -evidence: C
        -source: [vendor-program, capture]
      - id: keyed_payload
        size-eos: true
        if: is_answer
        doc: "A1: the memory usage, 3 bytes. A2: the model code (6 ASCII characters) and mtx_ptn (2 bytes), each byte keyed."
        -evidence: C
        -source: [vendor-program, capture]
    instances:
      is_answer:
        value: '_io.size > 0'
        doc: "True for an answer; the request has no body."
        -evidence: C
        -source: [vendor-program, capture]
      plain_payload:
        pos: 1
        type: keyed_byte(key)
        repeat: expr
        repeat-expr: keyed_payload.size
        if: is_answer
        doc: "The payload byte by byte with the unkeyed value of each. For A2 the first six are the ASCII model code."
        -evidence: C
        -source: [vendor-program, capture]
      usage:
        value: '(((keyed_payload[0] - key) & 255) << 16) | (((keyed_payload[1] - key) & 255) << 8) | ((keyed_payload[2] - key) & 255)'
        if: is_answer and command == 0x31 and keyed_payload.size == 3
        doc: "A1 answer: the unkeyed memory usage, the size of the radio image in bytes (129,011 = 0x01F7F3 on the radio)."
        -evidence: E
        -source: [capture, radio]
      mtx_ptn:
        value: '(((keyed_payload[6] - key) & 255) << 8) | ((keyed_payload[7] - key) & 255)'
        if: is_answer and command == 0x32 and keyed_payload.size == 8
        doc: "A2 answer: the unkeyed two bytes after the model code. Meaning unknown; read, never used."
        -evidence: '?'
        -source: [vendor-program, capture]
  unknown_body:
    doc: "Whatever follows a command digit that is not 0, 1 or 2: kept as it is."
    seq:
      - id: rest
        size-eos: true
        doc: "The body bytes, kept as they are."
        -evidence: '?'
        -source: [capture]
