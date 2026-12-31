//! The library `learn`: tables, gradients and models that learn.

mod common;

use common::*;

#[test]
fn tables() {
    program(
        r#"import "learn"
fn slow(a: Tensor, b: Tensor) -> Tensor {
    let mut out = zeros(a.rows, b.cols)
    for i in 0..a.rows {
        for j in 0..b.cols {
            let mut sum = 0.0
            for k in 0..a.cols { sum += a.data[i * a.cols + k] * b.data[k * b.cols + j] }
            out.data[i * b.cols + j] = sum
        }
    }
    out
}
fn main() {
    print(product(tensor([[1.0, 2.0], [3.0, 4.0]]), tensor([[5.0], [6.0]])))
    print(product(zeros(2, 0), zeros(0, 1)))
    print(tensor([[1.0, 2.0], [3.0, 4.0]]).row_of(1))
    provide { SeededRandom(1) } {
        // The largest one is shared between processor cores.
        for n in [1, 3, 17, 70, 200] {
            let a = random_table(n, n + 3, 1.0)
            let b = random_table(n + 3, n + 1, 1.0)
            let right = slow(a, b).data
            let found = product(a, b).data
            for i, x in found { assert (x - right[i]).abs() < 0.0000000001 }
        }
        let many = random_table(1, 10000, 2.0).data
        let mut sum = 0.0
        for x in many { sum += x }
        assert (sum / 10000.0).abs() < 0.1 && (dot(many, many) / 10000.0 - 4.0).abs() < 0.3
        let c = chances([1.0, 2.0, 3.0], 1.0)
        assert (c.fold(0.0, (s, x) => s + x) - 1.0).abs() < 0.000001 && c[2] > c[1] && c[1] > c[0]
        assert range(0, 50).map(i => choose([0.0, 1.0, 0.0])).all(i => i == 1)
    }
}"#,
        "Tensor { rows: 2, cols: 1, data: floats([17.0, 39.0]) }\nTensor { rows: 2, cols: 1, data: floats([0.0, 0.0]) }\n[3.0, 4.0]",
    );
    let stops = |code: &str, want: &str| {
        let (ok, _, err) = on("run", &format!("import \"learn\"\nfn main() {{\n{code}\n}}"));
        assert!(!ok && err.contains(want), "{code}\nwanted: {want}\ngot: {err}");
    };
    stops("product(zeros(2, 3), zeros(2, 3))", "product: 2x3 and 2x3 don't fit together");
    stops("product(Tensor { rows: 2, cols: 2, data: new_floats(3) }, zeros(2, 2))", "these tables don't fit together");
    stops("tensor([[1.0], [1.0, 2.0]])", "tensor: the rows have 1 and 2 numbers");
    stops("provide { Recorder } { given(zeros(2, 3)).plus(given(zeros(2, 2))) }", "plus: 2x3 and 2x2 don't fit together");
    stops("provide { Recorder } { gradients([\"a\": zeros(2, 2)], w => w[\"a\"]) }", "gradients: the loss is one number, not 2x2");
    rejects("fn main() { native_product(new_floats(1), false, new_floats(1), false, 1, 1, 1) }", "native_product");
}

#[test]
fn gradients() {
    let (ok, out, err) = on(
        "run",
        r#"import "learn"

// The biggest difference between the gradients and what tiny changes of each weight do.
fn check(name: str, weights: [str: Tensor], loss: fn([str: Var]) -> Var) needs { Tape } {
    let g = gradients(weights, loss)
    let mut worst = 0.0
    for key, t in weights {
        for i in 0..t.data.len() {
            let h = 0.00001
            let mut up = weights
            up[key].data[i] += h
            let mut down = weights
            down[key].data[i] -= h
            let measured = (gradients(up, loss).loss - gradients(down, loss).loss) / (2.0 * h)
            let off = (measured - g.of[key].data[i]).abs()
            if off > worst { worst = off }
        }
    }
    print("${name}: ${if worst < 0.000001 { "right" } else { "WRONG ${worst}" }}")
}

fn main() {
    provide { SeededRandom(7), Recorder } {
        let a = random_table(6, 4, 1.0)
        let b = random_table(6, 4, 1.0)
        let c = random_table(4, 5, 1.0)
        let one = random_table(1, 4, 1.0)
        let goal = random_table(6, 4, 1.0)
        let w = ["a": a, "b": b, "c": c, "one": one]
        check("plus", w, w => w["a"].plus(w["b"]).plus(w["one"]).mean_square(goal))
        check("minus", w, w => w["a"].minus(w["b"]).minus(w["one"]).mean_square(goal))
        check("times", w, w => w["a"].times(w["b"]).times(w["one"]).mean_square(goal))
        check("used twice", w, w => w["a"].times(w["a"]).plus(w["a"]).mean_square(goal))
        check("scaled", w, w => w["a"].scaled(-2.5).mean_square(goal))
        check("matmul", w, w => w["a"].matmul(w["c"]).surprise([0, 1, 2, 3, 4, -1]))
        check("relu", w, w => w["a"].relu().mean_square(goal))
        check("tanh", w, w => w["a"].tanh().mean_square(goal))
        check("sigmoid", w, w => w["a"].sigmoid().mean_square(goal))
        check("silu", w, w => w["a"].silu().mean_square(goal))
        check("pick_rows", w, w => w["a"].pick_rows([5, 0, 0, 2, 3, 0]).mean_square(goal))
        check("reshape", w, w => w["a"].reshape(3, 8).surprise([7, 0, 3]))
        check("normalize", w, w => w["a"].normalize().mean_square(goal))
        check("attention, one head", w, w => w["a"].attention(w["b"], w["a"].times(w["b"]), 3, 1).mean_square(goal))
        check("attention, two heads", w, w => w["a"].attention(w["b"], w["a"].plus(w["one"]), 6, 2).mean_square(goal))
    }
}
"#,
    );
    assert!(ok, "{err}");
    assert_eq!(out.lines().filter(|l| l.ends_with(": right")).count(), 15, "{out}");
}

#[test]
fn learning() {
    // The same start gives the same model, on however many cores.
    program(
        r#"import "learn"
fn main() {
    provide { SeededRandom(5) } {
        let inputs = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]]
        let net = network([2, 8, 1]).train(inputs, [[0.0], [1.0], [1.0], [0.0]], 400, 0.05)
        assert net.predict(inputs).map(out => out[0].round()) == [0.0, 1.0, 1.0, 0.0]
        let copy: Result<Network, str> = from_json(to_json(net))
        assert copy == Result.Ok(net)

        let start = learner(["w": random_table(3, 2, 1.0), "unused": zeros(1, 1)], 0.1)
        let examples = range(0, 6).map(i => random_table(4, 3, 1.0))
        let one = (w: [str: Tensor], x: Tensor) => provide { Recorder } {
            gradients(w, v => given(x).matmul(v["w"]).surprise([0, 1, 1, 0]))
        }
        let weights = start.weights
        let a = start.improve(average(examples.map(x => one(weights, x))))
        let b = start.improve(average(examples.parallel_map(x => one(weights, x))))
        assert a == b && a.steps == 1 && a.loss > 0.0 && a.weights["w"] != weights["w"]
        assert a.weights["unused"] == weights["unused"]
        print("learned")
    }
}"#,
        "learned",
    );
}
