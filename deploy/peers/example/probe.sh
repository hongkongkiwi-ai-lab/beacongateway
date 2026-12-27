#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
mkdir -p example/target
rustc --target wasm32-wasip1 -C strip=symbols -O example/probe.rs -o example/target/probe.wasm
node --input-type=module - <<'JS'
import {readFileSync,mkdtempSync,rmSync} from 'node:fs';
import {identify,storeModule,grant,options} from './wasm.mjs';
import {execFileSync} from 'node:child_process';
import assert from 'node:assert/strict';
const dir=mkdtempSync('/tmp/wasm-probe-');
try {
  const bytes=readFileSync('example/target/probe.wasm'), hash=identify(bytes);
  storeModule(bytes,hash,dir);
  for(const scratch of [false,true]){
    grant(hash,scratch,dir);
    const output=execFileSync('/opt/homebrew/bin/wasmtime',options(hash,dir),{encoding:'utf8',env:{PROBE:'hidden'}});
    assert.equal(output.trim(),scratch?'isolated scratch':'no files');
    console.log(output.trim());
  }
} finally {rmSync(dir,{recursive:true})}
JS
