"""Writes the decision model without the parts for pictures and videos: decision_model.py <published file> <new file>.

llama.cpp refuses a file with parts it does not know. What reads the text and picks the answer stays as it is.
"""

import sys

from gguf import GGUFReader, GGUFValueType, GGUFWriter

published, new = sys.argv[1:]
reader = GGUFReader(published)
writer = GGUFWriter(new, "qwen35")
for name, field in reader.fields.items():
    # The writer makes the first two itself.
    if name.startswith(("GGUF.", "general.architecture", "qwen35.decision", "tokenizer.chat_template")):
        continue
    kind = field.types[0]
    writer.add_key_value(name, field.contents(), kind, field.types[-1] if kind == GGUFValueType.ARRAY else None)
for tensor in reader.tensors:
    if not tensor.name.startswith("decision."):
        writer.add_tensor(tensor.name, tensor.data, raw_dtype=tensor.tensor_type)
writer.write_header_to_file()
writer.write_kv_data_to_file()
writer.write_tensors_to_file()
writer.close()
