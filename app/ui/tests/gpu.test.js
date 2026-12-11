// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { DASH, gpuView, shortGpuName, vramPercent } from '../js/format.js';

const MIB = 1024 ** 2;
const running = {
  state: 'running', reason: null, name: 'NVIDIA GeForce Example 100', count: 1,
  utilization_percent: 37, memory_used_bytes: 1800 * MIB, memory_total_bytes: 10240 * MIB,
  temperature_c: 53.38, power_watts: 32.78, source: 'nvidia-smi',
};

test('short names drop the vendor and brand prefixes only', () => {
  assert.equal(shortGpuName('NVIDIA GeForce Example 100'), 'Example 100');
  assert.equal(shortGpuName('NVIDIA Example Pro'), 'Example Pro');
  assert.equal(shortGpuName('Tesla T4'), 'Tesla T4');
  assert.equal(shortGpuName(''), null);
  assert.equal(shortGpuName(undefined), null);
});

test('a running GPU shows usage, VRAM in GiB, temperature and power', () => {
  const v = gpuView(running);
  assert.equal(v.available, true);
  assert.equal(v.gpuValue, '37.0');
  assert.equal(v.gpuDetail, 'Example 100');
  assert.equal(v.temperature, '53 °C');
  assert.equal(v.power, '33 W');
  assert.equal(v.vramValue, '17.6');
  assert.equal(v.vramDetail, '1.8 of 10.0 GiB');
  assert.equal(v.title, 'NVIDIA GeForce Example 100');
});

test('unsupported fields are left out or dashed, never zero', () => {
  const v = gpuView({ ...running, utilization_percent: null, temperature_c: null, power_watts: null,
    memory_used_bytes: null });
  assert.equal(v.gpuValue, DASH);
  assert.equal(v.gpuDetail, 'Example 100');
  assert.equal(v.vramValue, DASH);
  assert.equal(v.vramDetail, DASH);
  assert.equal(vramPercent({ memory_used_bytes: 5, memory_total_bytes: 0 }), null);
});

test('more than one GPU says which one is shown', () => {
  assert.equal(gpuView({ ...running, count: 2 }).gpuDetail, 'Example 100 (1 of 2)');
});

test('starting and unavailable states explain themselves', () => {
  const starting = gpuView({ state: 'starting' });
  assert.equal(starting.available, false);
  assert.equal(starting.gpuValue, 'Starting…');
  assert.equal(gpuView(undefined).gpuValue, 'Starting…');
  const missing = gpuView({ state: 'unavailable', reason: 'nvidia-smi was not found.' });
  assert.equal(missing.gpuValue, 'Unavailable');
  assert.equal(missing.gpuDetail, 'nvidia-smi was not found.');
  assert.equal(missing.temperature, 'Not available');
  assert.equal(missing.power, 'Not available');
  assert.equal(missing.vramValue, DASH);
});
