// Use the Fire language from JavaScript, and give it to any AI model as tools.
//
//   import { Fire } from './fire-lang.mjs';
//
//   const fire = await Fire.start();
//   console.log((await fire.run('fn main() { print("hello") }')).text);
//
//   const tools = fire.tools('claude');               // or 'openai', which most other models also use
//   const result = await fire.call(name, arguments);  // when the model asks for a tool
//
//   const program = await fire.write(task, ask);      // with a model that can't use tools
//   fire.close();
//
// Needs Node 18 or later and nothing else. It starts `fire mcp` and talks to it.

import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

function find() {
  if (process.env.FIRE) return process.env.FIRE;
  const name = process.platform === 'win32' ? 'fire.exe' : 'fire';
  const near = fileURLToPath(new URL(`../../bin/${name}`, import.meta.url));
  return existsSync(near) ? near : 'fire';
}

/** The longest block of code in an answer, or all of it when there is none. */
function codeIn(answer) {
  answer = answer.replace(/<think>[\s\S]*?<\/think>/g, '');
  const blocks = [...answer.matchAll(/```[^\n]*\n([\s\S]*?)(?:```|$)/g)].map((m) => m[1]);
  return blocks.reduce((a, b) => (b.length > a.length ? b : a), blocks[0] ?? answer).trim();
}

export class Fire {
  #process;
  #waiting = new Map();
  #id = 0;
  #tools = [];
  #stopped;

  /** `allow` lets programs use more than printing, for example 'Fs,Http,Env'. */
  static async start({ command = find(), allow = '' } = {}) {
    const fire = new Fire();
    const args = allow ? ['mcp', '--allow', allow] : ['mcp'];
    fire.#process = spawn(command, args, { stdio: ['pipe', 'pipe', 'inherit'] });
    const stop = (why) => {
      fire.#stopped ??= new Error(why);
      for (const { reject } of fire.#waiting.values()) reject(fire.#stopped);
      fire.#waiting.clear();
    };
    fire.#process.on('error', (e) => stop(`can't start fire (${e.message}): set the environment variable FIRE to where it is`));
    fire.#process.on('close', () => stop('fire has stopped'));
    fire.#process.stdin.on('error', () => {});
    createInterface({ input: fire.#process.stdout }).on('line', (line) => {
      const { id, result, error } = JSON.parse(line);
      const waiting = fire.#waiting.get(id);
      fire.#waiting.delete(id);
      if (error) waiting?.reject(new RangeError(error.message));
      else waiting?.resolve(result);
    });
    await fire.#ask('initialize', {
      protocolVersion: '2025-11-25',
      capabilities: {},
      clientInfo: { name: 'fire-lang', version: '0.1.0' },
    });
    fire.#tools = (await fire.#ask('tools/list', {})).tools;
    return fire;
  }

  #ask(method, params) {
    return new Promise((resolve, reject) => {
      if (this.#stopped) return reject(this.#stopped);
      const id = ++this.#id;
      this.#waiting.set(id, { resolve, reject });
      this.#process.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
    });
  }

  /**
   * The tools in the form that the API of a model wants: 'claude', 'openai' for Chat Completions, which most
   * companies and local programs understand, or 'responses' for OpenAI's Responses API.
   */
  tools(style = 'claude') {
    if (style === 'claude') {
      return this.#tools.map((t) => ({ name: t.name, description: t.description, input_schema: t.inputSchema }));
    }
    if (style === 'openai') {
      return this.#tools.map((t) => ({
        type: 'function',
        function: { name: t.name, description: t.description, parameters: t.inputSchema },
      }));
    }
    if (style === 'responses') {
      return this.#tools.map((t) => ({
        type: 'function', name: t.name, description: t.description, parameters: t.inputSchema,
      }));
    }
    throw new RangeError("the style must be 'claude', 'openai' or 'responses'");
  }

  /** Does what a model asked for. Some APIs give the arguments as a text, which works too. */
  async call(name, args = {}) {
    if (typeof args === 'string') {
      try {
        args = JSON.parse(args || '{}');
      } catch (e) {
        return { ok: false, text: `error: the arguments aren't valid JSON: ${e.message}` };
      }
    }
    try {
      const result = await this.#ask('tools/call', { name, arguments: args });
      return { ok: !result.isError, text: result.content.map((c) => c.text).join('\n') };
    } catch (e) {
      if (e instanceof RangeError) return { ok: false, text: `error: ${e.message}` };
      throw e;
    }
  }

  /**
   * Lets any model write a program, also one that can't use tools: it gets the guide, and then its mistakes
   * until the program runs. Gives { ok, code, text }, where the text is what it printed or what is wrong.
   *
   * `ask` gets messages like { role: 'user', content: '...' } and returns the answer of the model.
   * `check` gets what the program printed and returns what is wrong with that, or nothing.
   * The rest can be `input`, `files` and `seconds`, as in `run`.
   */
  async write(task, ask, { check, tries = 5, ...more } = {}) {
    const rules = 'Write whole programs with a `main` function. Answer with only the program, in one ```fire block.';
    const start = [
      { role: 'system', content: `${await this.guide()}\n\n${rules}` },
      { role: 'user', content: task },
    ];
    let messages = start;
    let code = '';
    let wrong = 'no tries';
    for (let i = 0; i < tries; i++) {
      code = codeIn(await ask(messages));
      const { ok, text } = await this.run(code, more);
      wrong = ok ? undefined : text;
      const why = ok && (await check?.(text));
      if (why) wrong = `The program printed:\n${text.slice(0, 2000)}\n${why}`;
      if (!wrong) return { ok: true, code, text };
      // Only the last try, because small models have little room.
      messages = [
        ...start,
        { role: 'assistant', content: `\`\`\`fire\n${code}\n\`\`\`` },
        { role: 'user', content: `${wrong.slice(0, 4000)}\n\nCorrect this, and answer with the whole program.` },
      ];
    }
    return { ok: false, code, text: wrong };
  }

  /** The basics, or a topic such as 'web', or where a word such as 'sort_by' is explained. */
  async guide(topic = '') {
    return (await this.call('fire_guide', { topic })).text;
  }

  check(code, more = {}) {
    return this.call('fire_check', { code, ...more });
  }

  /** `more` can have `input`, `files` and `seconds`. */
  run(code, more = {}) {
    return this.call('fire_run', { code, ...more });
  }

  /** `more` can have `filter`, `files` and `seconds`. */
  test(code, more = {}) {
    return this.call('fire_test', { code, ...more });
  }

  close() {
    this.#process.stdin.end();
  }
}
