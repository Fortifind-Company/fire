# The same work as loop.fire, written the way Python programmers would.
import time


def fib(n):
    return n if n < 2 else fib(n - 1) + fib(n - 2)


def main():
    a = time.perf_counter()
    print(fib(30))
    b = time.perf_counter()
    size = 2000000
    sieve = [True]
    while len(sieve) < size:
        sieve += sieve
    count = 0
    for i in range(2, size):
        if sieve[i]:
            count += 1
            j = i * i
            while j < size:
                sieve[j] = False
                j += i
    print(count)
    c = time.perf_counter()
    print(f"fib {(b - a) * 1000:.0f} ms, sieve {(c - b) * 1000:.0f} ms")


main()
