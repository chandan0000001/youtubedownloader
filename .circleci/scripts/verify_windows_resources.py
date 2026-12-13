"""Bounded PE resource verification; never execute the Windows image on Linux."""
from pathlib import Path
import argparse
import struct


def inspect_resources(path, version):
    data = Path(path).read_bytes()
    def u16(at):
        return struct.unpack_from('<H', data, at)[0]
    def u32(at):
        return struct.unpack_from('<I', data, at)[0]
    if len(data) < 128 or data[:2] != b'MZ':
        raise ValueError('Missing DOS/PE header')
    pe = u32(0x3c)
    if data[pe:pe+4] != b'PE\0\0':
        raise ValueError('Missing PE signature')
    optional = pe + 24
    magic = u16(optional)
    if magic not in (0x10b, 0x20b):
        raise ValueError('Unsupported optional header')
    count = u16(pe + 6)
    if not 1 <= count <= 96:
        raise ValueError('Invalid section count')
    sections = optional + u16(pe + 20)
    def offset(rva, size=1):
        for n in range(count):
            section = sections + n*40
            address = u32(section+12)
            raw_size, raw = u32(section+16), u32(section+20)
            if address <= rva and rva+size <= address+raw_size:
                result = raw + rva-address
                if result+size <= len(data):
                    return result
        raise ValueError('Resource RVA outside bounded section data')
    directory = optional + (112 if magic == 0x20b else 96)
    base = offset(u32(directory+16), 16)
    def entries(relative):
        at = base+relative
        n = u16(at+12)+u16(at+14)
        if n > 256 or at+16+8*n > len(data):
            raise ValueError('Invalid resource directory bounds')
        return [(u32(at+16+8*i), u32(at+20+8*i)) for i in range(n)]
    root = dict(entries(0))
    if not {3, 14, 16}.issubset(root):
        raise ValueError('Windows icon/group/version resources are required')
    def blobs(pointer, depth=0):
        if depth > 4:
            raise ValueError('Excess resource nesting')
        if pointer & 0x80000000:
            out=[]
            for _, child in entries(pointer & 0x7fffffff):
                out.extend(blobs(child, depth+1))
            return out
        at=base+pointer
        size=u32(at+4)
        if size > 1024*1024:
            raise ValueError('Resource exceeds size bound')
        start=offset(u32(at),size)
        return [data[start:start+size]]
    groups=blobs(root[14])
    expected={16,24,32,48,64,128,256}
    dimensions=set()
    for group in groups:
        if len(group)<6 or struct.unpack_from('<HH',group)!=(0,1):
            raise ValueError('Malformed group icon')
        n=struct.unpack_from('<H',group,4)[0]
        if n>32 or len(group)<6+n*14:
            raise ValueError('Malformed group icon entry count')
        dimensions.update(group[6+i*14] or 256 for i in range(n))
    if not expected.issubset(dimensions):
        raise ValueError(f'Missing icon sizes: {expected-dimensions}')
    versions=blobs(root[16])
    text=b''.join(versions)
    for value in ['ProductName','ProTube','FileDescription','CompanyName','chandan0000001','FileVersion',version+'.0','ProductVersion',version,'InternalName','OriginalFilename','protube.exe']:
        if value.encode('utf-16le') not in text:
            raise ValueError('Missing Windows version metadata: '+value)
    return {'icon_sizes':sorted(dimensions),'version':version,'publisher':'chandan0000001'}

if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('executable')
    parser.add_argument('--version',required=True)
    args=parser.parse_args()
    print(inspect_resources(args.executable,args.version))
