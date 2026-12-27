"""An integer-only reference for DBreeze.Net8 ordered Single and Double fields.

Checks every record of FloatFields independently of either runtime's
formatter, parser and floating point representation.
"""

import sys
from pathlib import Path


def nearest(n, d):
    q, remainder = divmod(n, d)
    return q + (remainder * 2 > d or (remainder * 2 == d and q % 2 == 1))


def scale(n, d, base, exponent):
    if exponent >= 0:
        return n * base**exponent, d
    return n, d * base**-exponent


class Format:
    def __init__(self, single):
        self.single = single
        self.fraction, self.bias, self.precision = (23, 127, 7) if single else (52, 1023, 15)
        self.header, self.tail = (1, 3) if single else (2, 7)
        self.size = 4 if single else 8
        self.width = self.header + self.tail
        self.sign = 1 << (self.size*8 - 1)
        self.inf = (2*self.bias + 1) << self.fraction
        self.low, self.high = (45, 38) if single else (324, 308)
        self.flag = 1 << (8*self.header - 1)
        self.mask = (1 << (8*self.tail)) - 1

    def binary(self, n, d):
        if not n:
            return 0
        # Select the binade, clamp the quantum for subnormals, then round
        # once. A carry naturally crosses into the next exponent field.
        e = n.bit_length() - d.bit_length()
        a, b = scale(n, d, 2, -e)
        e = max(e - (a < b), 1 - self.bias)
        q = nearest(*scale(n, d, 2, self.fraction - e))
        return min(self.inf, ((e + self.bias - 1) << self.fraction) + q)

    def pack(self, negative, exponent, m):
        if negative:
            header, m = self.high - exponent, m ^ self.mask
        else:
            header = self.flag + self.low + exponent
        return header.to_bytes(self.header, "big") + m.to_bytes(self.tail, "big")

    def encode(self, bits):
        value = bits & (self.sign-1)
        if value == 0:
            return self.pack(False, 0, 0)
        e, q = divmod(value, 1 << self.fraction)
        q |= (e != 0) << self.fraction
        n, d = scale(q, 1, 2, max(e, 1) - self.bias - self.fraction)
        e = len(str(n)) - len(str(d))
        a, b = scale(n, d, 10, -e)
        e -= a < b
        m = nearest(*scale(n, d, 10, self.precision - 1 - e))
        if m == 10**self.precision:
            m //= 10
            e += 1
        return self.pack(bits >= self.sign, e, m if self.single else m*10)

    def decode(self, field):
        header = int.from_bytes(field[:self.header], "big")
        negative = header < self.flag
        exponent = self.high - header if negative else header - self.flag - self.low
        m = int.from_bytes(field[self.header:], "big") ^ (self.mask if negative else 0)
        if not m and not self.single:
            return 0
        # 1.144 recognizes exactly the two legacy finite endpoints.
        if not self.single and exponent == 308 and m == 1_797_693_134_862_320:
            return (self.sign if negative else 0) | (self.inf - 1)
        shift = max(7 if self.single else 1, len(str(m))) - 1
        if not m or exponent < -400:
            value = 0
        elif exponent > 400:
            value = self.inf
        else:
            value = self.binary(*scale(m, 1, 10, exponent-shift))
        return value | (self.sign if negative else 0)

    def samples(self):
        state = 0xABC123
        k = self.fraction
        for service in range(4 * (self.bias+1)):
            for sample in range(128):
                state = (state*6364136223846793005+1442695040888963407) % (1 << 64)
                if sample < 8:
                    m = sample
                elif sample < 16:
                    m = (1 << k) + 7 - sample
                elif sample < 24:
                    m = (1 << (k-1)) + sample - 20
                else:
                    m = state >> (64-k)
                yield (service << k) | m

    def edges(self):
        def centers():
            for e in range(-self.low, self.high+1):
                yield self.binary(*scale(1, 1, 10, e))
            power = 10**self.precision
            for k in range(1, 24):
                if 5**k >= 10*power:
                    break
                lo = -(-power // 5**k) | 1
                hi = min((10*power-1) // 5**k, (1 << (self.fraction+1))-1)
                odds = range(lo, hi+1, 2)
                for q in (odds if len(odds) <= 17 else (*odds[:8], *odds[-8:])):
                    yield self.binary(q, 1 << k)
        for bits in centers():
            for offset in range(-2,3):
                n = max(0, bits+offset)
                yield n
                yield n | self.sign

    def raw(self):
        state = 17
        leading = 10**(6 if self.single else 15)
        for header in range(2*self.flag):
            negative = header < self.flag
            exponent = self.high-header if negative else header-self.flag-self.low
            for m in (0, 1, leading-1, leading, leading*10-1, self.mask):
                yield self.pack(negative, exponent, m)
            for _ in range(2):
                state = (state*6364136223846793005+1442695040888963407) % (1 << 64)
                yield self.pack(negative, exponent, state & self.mask)
        for e in range(-self.low, self.high+1):
            for digits in range(len(str(self.mask))):
                for delta in (-1,0,1):
                    for negative in (False,True):
                        yield self.pack(negative, e, 10**digits + delta)

    def records(self, kind):
        if kind == "raw":
            for field in self.raw():
                yield field + self.decode(field).to_bytes(self.size,"little")
            return
        for bits in self.edges() if kind == "ties" else self.samples():
            prefix = bits.to_bytes(self.size,"little") if kind == "ties" else b""
            if (bits & (self.sign-1)) >= self.inf:
                yield prefix + bytes([1 if self.single else 2]) + bytes(self.width+self.size)
                continue
            field = self.encode(bits)
            yield prefix + bytes([0]) + field + self.decode(field).to_bytes(self.size,"little")


def reference(label):
    return Format(label.endswith("32")).records(label[:-2])


def verify(data, records, label, base, width):
    for i in range(0,len(data),width):
        expected = next(records, None)
        if data[i:i+width] != expected:
            sys.exit(f"Integer reference {label} case {base+i//width}: expected {expected!r}, got {data[i:i+width].hex()}")


if __name__ == "__main__":
    with Path(sys.argv[1]).open("rb") as f:
        for label in ("f32","f64","ties32","ties64","raw32","raw64"):
            count = 0
            for expected in reference(label):
                actual = f.read(len(expected))
                if actual != expected:
                    sys.exit(f"Integer reference {label} case {count}: expected {expected.hex()}, got {actual.hex()}")
                count += 1
            print(f"PASS integer reference {label}, {count} records")
        if f.read(1):
            sys.exit("Unexpected trailing float records")
