// 嵌入 Rust 可执行文件。mode 由编译期包装器指定，不从网络、argv 或环境取值。
// 预装和授权发布各自在私有目录从相同摘要重建，管理员绝不运行候选包的脚本。
'use strict'
const fs = require('node:fs')
const path = require('node:path')
const crypto = require('node:crypto')
const { execFileSync } = require('node:child_process')
const check = require('node:assert/strict')
const input = JSON.parse(process.argv[1])
const { name, current, target, archive, digest, uid, nonce, installed, manager, proof } = input
const prefix = '/usr/local'
const owner = 0
const adminTemp = '/private/tmp'
const main = path.join(prefix, 'lib/node_modules')
const npm = path.join(main, 'npm')
const managerEntry = path.join(npm, 'bin/npm-cli.js')
const node = path.join(prefix, 'bin/node')
const publish = mode === 'publish'
const verify = mode === 'verify'
const stage = publish ? path.join(adminTemp, 'orbit-npm-admin-' + nonce)
  : path.join(path.dirname(archive), verify ? 'verify' : 'preview')
const candidatePrefix = path.join(stage, 'prefix')
const supported = new Map([
  ['npm', { npm: 'bin/npm-cli.js', npx: 'bin/npx-cli.js' }],
  ['corepack', { corepack: 'dist/corepack.js' }],
  ['@open-dy/interest-card-cli', { 'interest-card-cli': 'dist/bin/interest-card-cli.js' }]
])
const bins = supported.get(name)
check(bins && Number.isSafeInteger(uid) && uid > 0)
check(/^[0-9a-f]{24}$/.test(nonce) && /^[0-9a-f]{128}$/.test(digest))
check([current, target].every(v => /^\d+\.\d+\.\d+$/.test(v)))
check(process.getuid() === (publish ? owner : uid))
check(path.isAbsolute(archive) && path.basename(archive) === 'package.tgz')
check(mode === 'preview' || (/^[0-9a-f]{64}$/.test(proof) && (verify || publish)))
const live = path.join(main, name)
const candidate = path.join(candidatePrefix, 'lib/node_modules', name)
const previous = path.join(stage, 'previous')
const sha = (bytes, algo = 'sha256') => crypto.createHash(algo).update(bytes).digest('hex')
const metadata = p => JSON.parse(fs.readFileSync(path.join(p, 'package.json'), 'utf8'))

// 仅容许 npm 生成的相对 .bin 链接。其他资源必须可由普通用户读取、目录可遍历。
function accessible(p, user, directory) {
  const m = fs.lstatSync(p)
  check(m.uid === user && !(m.mode & 0o6022))
  check(directory ? m.isDirectory() && (m.mode & 5) === 5 : m.isFile() && (m.mode & 4))
  return m
}
function parents(p) {
  for (;;) {
    accessible(p, owner, true)
    if (p === prefix) break
    check(p.startsWith(prefix + '/'))
    p = path.dirname(p)
  }
}
function tree(root, user) {
  const hash = crypto.createHash('sha256')
  function visit(p) {
    const m = fs.lstatSync(p)
    const rel = path.relative(root, p)
    if (m.isSymbolicLink()) {
      const bin = path.dirname(p)
      const to = fs.readlinkSync(p)
      check(m.uid === user && bin.endsWith('/node_modules/.bin') && to.startsWith('../'))
      check(to.slice(3).split('/').every(x => x && x !== '..' && x !== '.'))
      const resolved = path.resolve(bin, to)
      check(resolved.startsWith(root + '/') && fs.realpathSync(p) === resolved)
      check(accessible(resolved, user, false).mode & 1)
      hash.update(JSON.stringify([rel, 'link', to]))
      return
    }
    accessible(p, user, m.isDirectory())
    hash.update(JSON.stringify([rel, m.mode, m.isDirectory() ? null : sha(fs.readFileSync(p))]))
    if (m.isDirectory()) for (const leaf of fs.readdirSync(p).sort()) visit(path.join(p, leaf))
  }
  visit(root)
  return hash.digest('hex')
}
function validatePackage(base, dir, user, expected) {
  const result = tree(dir, user)
  const pkg = metadata(dir)
  check(pkg.name === name && pkg.version === expected && pkg.private !== true)
  for (const [bin, rel] of Object.entries(bins)) {
    check([rel, './' + rel].includes(pkg.bin[bin]))
    const entry = path.join(dir, rel)
    const link = path.join(base, 'bin', bin)
    const stat = fs.lstatSync(link)
    check(stat.uid === user && stat.isSymbolicLink())
    check(fs.realpathSync(link) === entry && (accessible(entry, user, false).mode & 1))
  }
  // Corepack 可选命令可能由用户另行管理。不创建或覆盖别名，只保护原有的 Corepack 链接。
  if (name === 'corepack') for (const cmd of ['pnpm', 'pnpx', 'yarn', 'yarnpkg']) {
    const link = path.join(prefix, 'bin', cmd)
    if (!fs.lstatSync(link, { throwIfNoEntry: false })?.isSymbolicLink()) continue
    const to = path.resolve(path.dirname(link), fs.readlinkSync(link))
    if (!to.startsWith(live + '/')) continue
    const rel = 'dist/' + cmd + '.js'
    check(to === path.join(live, rel) && [rel, './' + rel].includes(pkg.bin[cmd]))
    check(accessible(path.join(dir, rel), user, false).mode & 1)
  }
  return result
}
function original() {
  parents(path.dirname(live))
  parents(path.join(prefix, 'bin'))
  const m = fs.lstatSync(live, { bigint: true })
  check(String(m.ino) === installed.ino && String(m.dev) === installed.dev)
  check(sha(fs.readFileSync(path.join(live, 'package.json'))) === installed.package)
  validatePackage(prefix, live, owner, current)
  if (live !== npm) tree(npm, owner)
  check(sha(fs.readFileSync(managerEntry)) === manager.npmCli)
  check(sha(fs.readFileSync(path.join(npm, 'package.json'))) === manager.npmMetadata)
  const runtime = fs.lstatSync(node, { bigint: true })
  check(String(runtime.dev) === manager.dev && String(runtime.ino) === manager.ino)
  check(accessible(node, owner, false).mode & 1)
}

process.umask(0o077)
fs.mkdirSync(stage, { mode: 0o700 })
const env = {
  HOME: stage, TMPDIR: stage, PATH: '/usr/bin:/bin:/usr/sbin:/sbin',
  NO_UPDATE_NOTIFIER: '1', COREPACK_ENABLE_NETWORK: '0', NODE_DISABLE_COMPILE_CACHE: '1'
}
function run(args, timeout) {
  return execFileSync(node, args, { cwd: stage, env, timeout, encoding: 'utf8',
    stdio: ['ignore','pipe','pipe'] }).trim()
}
function smoke(dir) {
  check(!publish && process.getuid() === uid)
  for (const rel of Object.values(bins)) {
    check.equal(run([path.join(dir, rel), '--version'], 15000), target)
  }
}
if (verify) {
  check.equal(validatePackage(prefix, live, owner, target), proof)
  smoke(live)
  process.stdout.write(proof)
} else {
  original()
  const fd = fs.openSync(archive, fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW | fs.constants.O_NONBLOCK)
  const info = fs.fstatSync(fd)
  check(info.isFile() && info.nlink === 1 && info.uid === uid && info.size > 0 && info.size <= 67108864)
  const bytes = fs.readFileSync(fd)
  fs.closeSync(fd)
  check.equal(sha(bytes, 'sha512'), digest)
  const copy = path.join(stage, 'package.tgz')
  fs.writeFileSync(copy, bytes, { mode: 0o600, flag: 'wx' })
  check.equal(sha(fs.readFileSync(copy), 'sha512'), digest)

  // 077 只保护暂存区和原包。子进程的 022 保证普通用户能读取模块、运行所有入口。
  process.umask(0o022)
  run([managerEntry, 'install', '--global', '--prefix=' + candidatePrefix,
    '--registry=https://registry.npmjs.org/', '--cache=' + path.join(stage, 'cache'),
    '--userconfig=/dev/null', '--globalconfig=/var/empty/.npmrc', '--ignore-scripts',
    '--no-audit', '--no-fund', '--no-update-notifier', '--', copy], 300000)
  process.umask(0o077)
  const fingerprint = validatePackage(candidatePrefix, candidate, process.getuid(), target)
  if (!publish) {
    smoke(candidate)
    check.equal(validatePackage(candidatePrefix, candidate, uid, target), fingerprint)
    process.stdout.write(fingerprint)
  } else {
    // 两次安装之间即使间接依赖漂移也拒绝发布。只换已核准的包目录，现有命令链接不动。
    check.equal(fingerprint, proof)
    original()
    check(fs.lstatSync(live).dev === fs.lstatSync(candidate).dev)
    process.on('SIGTERM', () => { process.exitCode = 1 })
    process.on('SIGINT', () => { process.exitCode = 1 })
    fs.renameSync(live, previous)
    let changed = false
    try {
      fs.renameSync(candidate, live)
      changed = true
      check.equal(validatePackage(prefix, live, owner, target), proof)
    } catch (error) {
      if (changed) fs.renameSync(live, candidate)
      fs.renameSync(previous, live)
      throw error
    }
  }
}
