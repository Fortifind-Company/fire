# The same as library.fire, with ctypes.
import ctypes
import ctypes.util
import sys
import time

c = ctypes.CDLL("ucrtbase" if sys.platform == "win32" else ctypes.util.find_library("c"))


class Parts(ctypes.Structure):
    _fields_ = [("quotient", ctypes.c_int), ("rest", ctypes.c_int)]


Compare = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int))
c.abs.argtypes, c.abs.restype = [ctypes.c_int], ctypes.c_int
c.strlen.argtypes, c.strlen.restype = [ctypes.c_char_p], ctypes.c_size_t
c.div.argtypes, c.div.restype = [ctypes.c_int, ctypes.c_int], Parts
c.qsort.argtypes, c.qsort.restype = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_size_t, Compare], None


def show(name, count, start):
    print(f"{name}: {(time.perf_counter() - start) * 1e9 / count:.0f} ns each")


def main():
    total = 0
    start = time.perf_counter()
    for i in range(2000000):
        total += c.abs(-i)
    show("numbers", 2000000, start)

    start = time.perf_counter()
    for i in range(2000000):
        total += c.strlen("hello world".encode())
    show("texts", 2000000, start)

    start = time.perf_counter()
    for i in range(1000000):
        total += c.div(i, 7).rest
    show("structs", 1000000, start)

    start = time.perf_counter()
    count = 200000
    items = (ctypes.c_int * count)(*[i * 7919 % 200003 for i in range(count)])
    c.qsort(items, count, 4, Compare(lambda a, b: a[0] - b[0]))
    show("sorting, for one item", count, start)
    print(total + items[5])


main()
