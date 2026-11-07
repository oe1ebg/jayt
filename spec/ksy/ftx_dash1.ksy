meta:
  id: ftx_dash1
  title: ADMS-19 .FTX-1 container (MS-NRBF stream around the FTX-1 radio image)
  file-extension: FTX-1
  endian: le
  encoding: UTF-8
  imports:
    - ftx1_image
doc: |
  An ADMS-19 .FTX-1 file is a .NET BinaryFormatter stream (MS-NRBF) that holds one
  ADMS19.FObject. The object has four members: the radio image (byte array), a model
  code string, a memory-usage integer and a comments dictionary
  (string -> string[]) with the keys MEM-CH (1,125 entries) and HOME (5 entries).
  The stream is a fixed prefix (541 bytes), the radio image verbatim, and a trailer that
  holds the comments dictionary and ends with the MessageEnd record. Only the trailer
  changes size (when comments are not empty). Offsets and sizes: see dictionary fields.json.
  Parsing note: the trailer is parsed as a flat sequence of NRBF records up to MessageEnd.
  Array items and the member values of a ClassWithId record are ordinary records that follow the
  header record in that sequence; item counts (null runs count as their run length) match the
  array length field.
seq:
  - id: prefix
    type: prefix_t
    doc: Stream header, library, FObject class description, member values and byte-array header (541 bytes in every known file).
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: image
    type: ftx1_image
    size: prefix.array_header.length
    doc: The radio image, embedded verbatim and unencrypted; its length is the byte-array length (129,011).
    -evidence: C
    -source: [vendor-program, vendor-file]
  - id: trailer
    type: trailer_t
    doc: Comments dictionary graph and MessageEnd; variable size.
    -evidence: C
    -source: [vendor-program, vendor-file]
enums:
  record_type:
    0: serialized_stream_header
    1: class_with_id
    2: system_class_with_members
    3: class_with_members
    4: system_class_with_members_and_types
    5: class_with_members_and_types
    6: binary_object_string
    7: binary_array
    8: member_primitive_typed
    9: member_reference
    10: object_null
    11: message_end
    12: binary_library
    13: object_null_multiple_256
    14: object_null_multiple
    15: array_single_primitive
    16: array_single_object
    17: array_single_string
  binary_type:
    0: primitive
    1: string
    2: object
    3: system_class
    4: user_class
    5: object_array
    6: string_array
    7: primitive_array
  primitive_type:
    1: boolean
    2: byte
    3: char
    6: double
    7: int16
    8: int32
    9: int64
    10: sbyte
    11: single
    12: time_span
    13: date_time
    14: uint16
    15: uint32
    16: uint64
    17: null_value
    18: string
types:
  varint7:
    doc: NRBF length prefix, 7 bits per byte, least significant group first, high bit set on all but the last byte.
    seq:
      - id: groups
        type: u1
        repeat: until
        repeat-until: (_ & 0x80) == 0
        doc: Bytes of the varint (1 to 5); strings in this format use 1 or 2.
        -evidence: C
        -source: [vendor-program, vendor-file]
    instances:
      value:
        value: >-
          (groups[0] & 0x7f)
          + (groups.size > 1 ? (groups[1] & 0x7f) << 7 : 0)
          + (groups.size > 2 ? (groups[2] & 0x7f) << 14 : 0)
          + (groups.size > 3 ? (groups[3] & 0x7f) << 21 : 0)
          + (groups.size > 4 ? (groups[4] & 0x7f) << 28 : 0)
        doc: Decoded length in bytes.
        -evidence: C
        -source: [vendor-program, vendor-file]
  nrbf_string:
    doc: Length-prefixed UTF-8 string.
    seq:
      - id: length
        type: varint7
        doc: Length of the text in bytes.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: text
        type: str
        size: length.value
        doc: The text, UTF-8, no terminator.
        -evidence: C
        -source: [vendor-program, vendor-file]
  prefix_t:
    doc: The 541 bytes before the radio image. Fixed template except for the model code, the memory usage and the byte-array length.
    seq:
      - id: stream_header
        type: stream_header_t
        doc: Serialized stream header record.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: library
        type: library_record_t
        doc: Library record naming the ADMS19 assembly.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: root_class
        type: fobject_class_t
        doc: Class description of ADMS19.FObject with its four members.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: member_values
        type: fobject_values_t
        doc: Values of the four members (two references, the model code, the memory usage).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: array_header
        type: array_header_t
        doc: Header of the byte array whose elements are the radio image.
        -evidence: C
        -source: [vendor-program, vendor-file]
    instances:
      model_code:
        value: member_values.model_code.value.text
        doc: Model code text; the loader accepts only AH084M.
        -evidence: C
        -source: [vendor-program, vendor-file]
      memory_usage:
        value: member_values.memory_usage
        doc: Declared memory usage; the loader accepts only 129011 (the image length).
        -evidence: C
        -source: [vendor-program, vendor-file]
  stream_header_t:
    doc: Serialized stream header record (17 bytes).
    seq:
      - id: record_type
        type: u1
        enum: record_type
        doc: Record type, always 0 (serialized stream header).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: root_id
        type: s4
        doc: Object id of the root object (1, the FObject).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: header_id
        type: s4
        doc: Header object id, always -1 (none).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: major_version
        type: s4
        doc: Format major version, always 1.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: minor_version
        type: s4
        doc: Format minor version, always 0.
        -evidence: C
        -source: [vendor-program, vendor-file]
  library_record_t:
    doc: Binary library record.
    seq:
      - id: record_type
        type: u1
        enum: record_type
        doc: Record type, always 12 (binary library).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: library_id
        type: s4
        doc: Library id referenced by class records (2).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: library_name
        type: nrbf_string
        doc: Assembly name, ADMS19 with version 1.0.1.0, neutral culture, no public key token.
        -evidence: C
        -source: [vendor-program, vendor-file]
  additional_info_t:
    doc: Extra type information that follows the member type list; its content depends on the binary type of the member.
    params:
      - id: binary_type
        type: u1
    seq:
      - id: primitive_type
        type: u1
        enum: primitive_type
        if: binary_type == 0 or binary_type == 7
        doc: Primitive type of the member (binary type primitive) or of the array elements (primitive array).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: class_name
        type: nrbf_string
        if: binary_type == 3 or binary_type == 4
        doc: Type name of a system class (3) or class (4) member.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: class_library_id
        type: s4
        if: binary_type == 4
        doc: Library id for a class member (not present in known files).
        -evidence: '?'
        -source: [vendor-program]
  class_header_t:
    doc: Common head of the class-with-members-and-types records, from the object id to the additional type information.
    seq:
      - id: object_id
        type: s4
        doc: Object id of the class instance.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: class_name
        type: nrbf_string
        doc: Full class name.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: member_count
        type: s4
        doc: Number of members.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: member_names
        type: nrbf_string
        repeat: expr
        repeat-expr: member_count
        doc: Member names in declaration order.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: member_types
        type: u1
        repeat: expr
        repeat-expr: member_count
        doc: Binary type code of each member (0 primitive, 1 string, 3 system class, 7 primitive array).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: member_infos
        type: additional_info_t(member_types[_index])
        repeat: expr
        repeat-expr: member_count
        doc: Additional type information of each member, present only for the binary types that need it.
        -evidence: C
        -source: [vendor-program, vendor-file]
  fobject_class_t:
    doc: Class-with-members-and-types record of ADMS19.FObject.
    seq:
      - id: record_type
        type: u1
        enum: record_type
        doc: Record type, always 5 (class with members and types).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: header
        type: class_header_t
        doc: Object id 1, class name ADMS19.FObject, members buffer, modelCode, memoryUsage and comments.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: library_id
        type: s4
        doc: Library id of the class (2).
        -evidence: C
        -source: [vendor-program, vendor-file]
  member_reference_t:
    doc: Member reference record with its leading record type byte (5 bytes).
    seq:
      - id: record_type
        type: u1
        enum: record_type
        doc: Record type, always 9 (member reference).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: id_ref
        type: s4
        doc: Object id that is referenced.
        -evidence: C
        -source: [vendor-program, vendor-file]
  string_record_t:
    doc: Binary object string record with its leading record type byte.
    seq:
      - id: record_type
        type: u1
        enum: record_type
        doc: Record type, always 6 (binary object string).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: object_id
        type: s4
        doc: Object id of the string.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: value
        type: nrbf_string
        doc: The string.
        -evidence: C
        -source: [vendor-program, vendor-file]
  fobject_values_t:
    doc: Member values of the FObject, in member order. Primitive members have no record header.
    seq:
      - id: buffer_ref
        type: member_reference_t
        doc: Reference to the byte array (object id 3) that follows these values.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: model_code
        type: string_record_t
        doc: The model code string (object id 4).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: memory_usage
        type: u4
        doc: Memory usage, unsigned 32-bit, raw value without record header.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: comments_ref
        type: member_reference_t
        doc: Reference to the comments dictionary (object id 5) in the trailer.
        -evidence: C
        -source: [vendor-program, vendor-file]
  array_header_t:
    doc: Array-of-primitives record header (10 bytes); the elements follow directly.
    seq:
      - id: record_type
        type: u1
        enum: record_type
        doc: Record type, always 15 (single-dimension primitive array).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: object_id
        type: s4
        doc: Object id of the array (3).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: length
        type: s4
        doc: Number of elements; equals the image size in bytes.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: element_type
        type: u1
        enum: primitive_type
        doc: Element type, always 2 (byte).
        -evidence: C
        -source: [vendor-program, vendor-file]
  trailer_t:
    doc: Flat sequence of records from the end of the image to MessageEnd.
    seq:
      - id: records
        type: record
        repeat: until
        repeat-until: _.record_type == record_type::message_end
        doc: Records of the comments dictionary graph; the last one is MessageEnd.
        -evidence: C
        -source: [vendor-program, vendor-file]
    instances:
      dictionary_class:
        value: records[0].body.as<class_members_body>
        doc: Class description and member values of the comments Dictionary, always the first trailer record.
        -evidence: C
        -source: [vendor-program, vendor-file]
      dictionary_version:
        value: dictionary_class.values[0].primitive.as<s4>
        doc: Modification counter of the comments dictionary; the only byte that differs between two saves with identical content.
        -evidence: C
        -source: [vendor-program, vendor-file]
      hash_size:
        value: dictionary_class.values[2].primitive.as<s4>
        doc: Bucket-count member of the dictionary (3 in known files).
        -evidence: C
        -source: [vendor-program, vendor-file]
  record:
    doc: Generic NRBF record; the record type byte selects the body.
    seq:
      - id: record_type
        type: u1
        enum: record_type
        doc: Record type byte.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: body
        type:
          switch-on: record_type
          cases:
            'record_type::class_with_id': class_with_id_body
            'record_type::system_class_with_members_and_types': class_members_body(false)
            'record_type::class_with_members_and_types': class_members_body(true)
            'record_type::binary_object_string': string_body
            'record_type::binary_array': binary_array_body
            'record_type::member_reference': member_reference_body
            'record_type::binary_library': library_body
            'record_type::object_null_multiple_256': null_multiple_256_body
            'record_type::object_null_multiple': null_multiple_body
            'record_type::array_single_primitive': array_header_body
            'record_type::array_single_string': array_single_string_body
        doc: Body of the record; absent for object_null and message_end.
        -evidence: C
        -source: [vendor-program, vendor-file]
  class_with_id_body:
    doc: Class instance that reuses the member description of an earlier class; its member values follow as separate records.
    seq:
      - id: object_id
        type: s4
        doc: Object id of the instance (negative in known files).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: metadata_id
        type: s4
        doc: Object id of the class record that holds the member description.
        -evidence: C
        -source: [vendor-program, vendor-file]
  class_members_body:
    doc: Class with members and types (system class when without a library id), followed by the member values.
    params:
      - id: with_library
        type: bool
    seq:
      - id: header
        type: class_header_t
        doc: Object id, class name, member names, types and type details.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: library_id
        type: s4
        if: with_library
        doc: Library id; present only for the non-system class record.
        -evidence: '?'
        -source: [vendor-program]
      - id: values
        type: member_value(header.member_types[_index], header.member_infos[_index])
        repeat: expr
        repeat-expr: header.member_count
        doc: Member values in member order; a primitive member is raw, any other member is a record.
        -evidence: C
        -source: [vendor-program, vendor-file]
  member_value:
    doc: Value of one class member.
    params:
      - id: binary_type
        type: u1
      - id: info
        type: additional_info_t
    seq:
      - id: primitive
        type:
          switch-on: info.primitive_type
          cases:
            'primitive_type::int32': s4
            'primitive_type::uint32': u4
            'primitive_type::byte': u1
        if: binary_type == 0
        doc: Raw primitive value (dictionary version and hash size are int32).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: reference
        type: record
        if: binary_type != 0
        doc: Member stored as a record (reference, string or class).
        -evidence: C
        -source: [vendor-program, vendor-file]
  string_body:
    doc: Body of a binary object string record.
    seq:
      - id: object_id
        type: s4
        doc: Object id of the string; later records can refer to it.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: value
        type: nrbf_string
        doc: The string (a key, or a comment text; may be empty).
        -evidence: C
        -source: [vendor-program, vendor-file]
  binary_array_body:
    doc: Body of a general array record (the key/value pair array); its elements follow as separate records.
    seq:
      - id: object_id
        type: s4
        doc: Object id of the array (7).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: array_type
        type: u1
        doc: Array kind, 0 for a single-dimension array.
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: rank
        type: s4
        doc: Number of dimensions (1).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: lengths
        type: s4
        repeat: expr
        repeat-expr: rank
        doc: Length of each dimension (2 pairs).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: lower_bounds
        type: s4
        repeat: expr
        repeat-expr: rank
        if: array_type == 3 or array_type == 4 or array_type == 5
        doc: Lower bounds; present only for offset array kinds, none in known files.
        -evidence: '?'
        -source: [vendor-program]
      - id: element_type
        type: u1
        enum: binary_type
        doc: Binary type of the elements (3, system class).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: element_info
        type: additional_info_t(element_type.to_i)
        doc: Type details of the elements (the key/value pair type name).
        -evidence: C
        -source: [vendor-program, vendor-file]
  member_reference_body:
    doc: Body of a member reference record.
    seq:
      - id: id_ref
        type: s4
        doc: Object id that is referenced; the shared empty comment string is referenced this way.
        -evidence: C
        -source: [vendor-program, vendor-file]
  library_body:
    doc: Body of a binary library record.
    seq:
      - id: library_id
        type: s4
        doc: Library id.
        -evidence: '?'
        -source: [vendor-program]
      - id: library_name
        type: nrbf_string
        doc: Assembly name.
        -evidence: '?'
        -source: [vendor-program]
  null_multiple_256_body:
    doc: Run of 1 to 255 null array items.
    seq:
      - id: null_count
        type: u1
        doc: Number of null items.
        -evidence: C
        -source: [vendor-program, vendor-file]
  null_multiple_body:
    doc: Run of null array items with a 32-bit count.
    seq:
      - id: null_count
        type: s4
        doc: Number of null items.
        -evidence: '?'
        -source: [vendor-program]
  array_header_body:
    doc: Body of a primitive array record (not used inside the trailer in known files).
    seq:
      - id: object_id
        type: s4
        doc: Object id of the array.
        -evidence: C
        -source: [vendor-program]
      - id: length
        type: s4
        doc: Number of elements.
        -evidence: C
        -source: [vendor-program]
      - id: element_type
        type: u1
        enum: primitive_type
        doc: Element type.
        -evidence: C
        -source: [vendor-program]
  array_single_string_body:
    doc: Body of a string array record; the items follow as separate records (strings, references, null runs).
    seq:
      - id: object_id
        type: s4
        doc: Object id of the array (10 and 13 in known files).
        -evidence: C
        -source: [vendor-program, vendor-file]
      - id: length
        type: s4
        doc: Number of items, counting each null of a null run (1,125 for MEM-CH, 5 for HOME).
        -evidence: C
        -source: [vendor-program, vendor-file]
