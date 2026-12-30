const fib = n => n < 2 ? n : fib(n - 1) + fib(n - 2)
const a = Date.now()
console.log(fib(30))
const b = Date.now()
const size = 2000000
let sieve = [true]
while (sieve.length < size) sieve = sieve.concat(sieve)
let count = 0
for (let i = 2; i < size; i++) {
  if (sieve[i]) {
    count++
    let j = i * i
    while (j < size) { sieve[j] = false; j += i }
  }
}
console.log(count)
const c = Date.now()
console.log(`fib ${b - a} ms, sieve ${c - b} ms`)
