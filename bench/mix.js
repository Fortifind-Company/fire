// The same work as mix.fire. Structs are copied, maps are sorted and whole numbers can't overflow
// in Fire, and this does none of that.
const step = (b, dt) => ({ x: b.x + b.v * dt, v: b.v - b.x * dt });
const now = () => performance.now();
const a = now();
const nums = [];
for (let i = 0; i < 300000; i++) nums.push(i);
console.log(nums.map((x) => x * 3).filter((x) => x % 2 === 0).reduce((s, x) => s + x, 0));
const b = now();
const counts = new Map();
for (let i = 0; i < 200000; i++) {
  const word = `w${i % 1000}`;
  counts.set(word, (counts.get(word) ?? 0) + 1);
}
console.log(counts.get("w7"));
const c = now();
let body = { x: 1, v: 0 };
for (let i = 0; i < 1000000; i++) body = step(body, 0.001);
console.log(Math.trunc(body.x));
const d = now();
let sum = 0;
for (let i = 1; i < 20000000; i++) sum += 1 / i;
console.log(Math.trunc(sum * 1000));
const e = now();
const ms = (x) => Math.round(x);
console.log(`lists ${ms(b - a)} ms, text and maps ${ms(c - b)} ms, structs ${ms(d - c)} ms, floats ${ms(e - d)} ms`);
