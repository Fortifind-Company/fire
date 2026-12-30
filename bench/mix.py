# The same work as mix.fire, written the way Python programmers would.
import time


class Body:
    __slots__ = ("x", "v")

    def __init__(self, x, v):
        self.x = x
        self.v = v


def step(b, dt):
    return Body(b.x + b.v * dt, b.v - b.x * dt)


def main():
    a = time.perf_counter()
    nums = []
    for i in range(300000):
        nums.append(i)
    print(sum(x for x in [x * 3 for x in nums] if x % 2 == 0))
    b = time.perf_counter()
    counts = {}
    for i in range(200000):
        word = f"w{i % 1000}"
        counts[word] = counts.get(word, 0) + 1
    print(counts["w7"])
    c = time.perf_counter()
    body = Body(1.0, 0.0)
    for i in range(1000000):
        body = step(body, 0.001)
    print(int(body.x))
    d = time.perf_counter()
    total = 0.0
    for i in range(1, 20000000):
        total += 1.0 / float(i)
    print(int(total * 1000.0))
    e = time.perf_counter()
    ms = [round((y - x) * 1000) for x, y in ((a, b), (b, c), (c, d), (d, e))]
    print("lists {} ms, text and maps {} ms, structs {} ms, floats {} ms".format(*ms))


main()
