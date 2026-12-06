// Read the Rust-generated target_features custom section without executing WASM.
export function wasmFeatures(bytes) {
  let offset = 8;
  const features = [];
  function unsigned(at) {
    let value = 0, shift = 0;
    for (;;) {
      if (at >= bytes.length || shift > 28) throw new Error('Invalid WASM section length');
      const part = bytes[at++];
      value |= (part & 127) << shift;
      if (!(part & 128)) return [value >>> 0, at];
      shift += 7;
    }
  }
  while (offset < bytes.length) {
    const kind = bytes[offset++];
    let [length, start] = unsigned(offset);
    const end = start + length;
    if (end > bytes.length) throw new Error('WASM section extends beyond module');
    if (kind === 0) {
      const [nameLength, nameStart] = unsigned(start);
      const name = bytes.subarray(nameStart, nameStart + nameLength).toString('utf8');
      if (name === 'target_features') {
        let [count, cursor] = unsigned(nameStart + nameLength);
        for (let index = 0; index < count; index++) {
          const required = bytes[cursor++] === 43;
          const [size, nameOffset] = unsigned(cursor);
          if (required) features.push(bytes.subarray(nameOffset, nameOffset + size).toString('utf8'));
          cursor = nameOffset + size;
        }
      }
    }
    offset = end;
  }
  return features;
}
