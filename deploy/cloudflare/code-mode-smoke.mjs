// Run under local workerd. The fixture accepts no external code or credentials.
import { execute, operations } from './code-mode.js';
export default {
  async fetch(_, env) {
    const allowed = operations(
      { CODE_LOADER: env.CODE_LOADER, CODE_READS: { a: ['get'], b: ['get'], c: ['get'] } },
      ['a', 'b']
    );
    const invoke = async (id, name, args) => ({ structuredContent: { id, name, ...args } });
    const run = async (code) =>
      JSON.parse((await execute(env.CODE_LOADER, allowed, code, invoke)).content[0].text);
    const result = await run(
      'return (await batch([{name:"a.get"},{name:"b.get"}])).map(x=>x.id).join("+")'
    );
    if (result !== 'a+b') throw Error('batch');
    for (const code of [
      'return await call("c.get")',
      'return await fetch("https://example.invalid")',
      'return "x".repeat(65537)',
      'for(let i=0;i<13;i++) await call("a.get"); return 0',
      'return await batch(Array(5).fill({name:"a.get"}))',
    ]) {
      try {
        await run(code);
      } catch {
        continue;
      }
      throw Error('Expected rejection');
    }
    return new Response('Dynamic Worker tests passed');
  },
};
