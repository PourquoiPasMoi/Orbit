// Verify a Tauri prehashed Minisign signature against the app's embedded key.
const fs = require('node:fs')
const crypto = require('node:crypto')
const assert = require('node:assert/strict')
const config = require('../src-tauri/tauri.conf.json')
const filename = process.argv[2]
const decode = (data) => Buffer.from(data, 'base64')
const lines = (data) => decode(data).toString('utf8').trimEnd().split(/\r?\n/)
const publicKey = decode(lines(config.plugins.updater.pubkey)[1])
const [, encoded, comment, globalSig] = lines(fs.readFileSync(filename + '.sig', 'utf8'))
const sig = decode(encoded)
assert.equal(sig.length, 74)
assert.equal(sig.subarray(0, 2).toString(), 'ED')
assert.deepEqual(sig.subarray(2, 10), publicKey.subarray(2, 10))
assert.ok(comment.startsWith('trusted comment: '))
assert.ok(comment.endsWith('\tversion:' + config.version))
const key = crypto.createPublicKey({
  format: 'der',
  type: 'spki',
  key: Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), publicKey.subarray(10)]),
})
const hash = crypto.createHash('blake2b512').update(fs.readFileSync(filename)).digest()
assert.ok(crypto.verify(null, hash, key, sig.subarray(10)), 'Installer signature mismatch')
const message = Buffer.concat([sig.subarray(10), Buffer.from(comment.slice('trusted comment: '.length))])
assert.ok(crypto.verify(null, message, key, decode(globalSig)), 'Signed comment mismatch')
console.log('Verified installer signature and version')
