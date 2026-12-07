local dev_path = '/dev/input/event9'
local f = io.open(dev_path, 'wb')
if not f then error('cannot open ' .. dev_path) end

local function u32(v)
  local b0 = v % 256
  local b1 = math.floor(v / 256) % 256
  local b2 = math.floor(v / 65536) % 256
  local b3 = math.floor(v / 16777216) % 256
  return string.char(b0, b1, b2, b3)
end

local function u16(v)
  local b0 = v % 256
  local b1 = math.floor(v / 256) % 256
  return string.char(b0, b1)
end

local function i32(v)
  if v < 0 then v = v + 4294967296 end
  return u32(v)
end

local function emit(kind, code, val)
  f:write(u32(0) .. u32(0) .. u16(kind) .. u16(code) .. i32(val))
  f:flush()
end

local tracking_id = 100

local function tap(x, y)
  tracking_id = (tracking_id % 250) + 1
  emit(3, 0x2f, 0)
  emit(3, 0x39, tracking_id)
  emit(3, 0x30, 30)
  emit(3, 0x32, 30)
  emit(3, 0x3a, 40)
  emit(3, 0x35, x)
  emit(3, 0x36, y)
  emit(0, 0, 0)
  os.execute('usleep 40000')
  emit(3, 0x2f, 0)
  emit(3, 0x3a, 0)
  emit(3, 0x39, -1)
  emit(0, 0, 0)
end

local total = 500
local x, y = 800, 800
local log_file = io.open('/var/tmp/pageturn500.log', 'w')
log_file:write('Starting 500 turns at ' .. os.date() .. '\n')
log_file:flush()

local start_t = os.time()
for i = 1, total do
  tap(x, y)
  os.execute('usleep 260000')
  if i % 50 == 0 or i == total then
    local p = io.popen("grep VmRSS /proc/$(pidof aristotle)/status 2>/dev/null")
    local rss = p:read('*a') or ''
    p:close()
    local line = string.format("Turn %d/%d (%ds elapsed) %s", i, total, os.time() - start_t, rss)
    log_file:write(line)
    log_file:flush()
    print(line)
  end
  if i == 250 then
    os.execute("dd if=/dev/fb0 bs=1280 count=1680 of=/var/tmp/turn250.raw 2>/dev/null")
  end
end
os.execute("dd if=/dev/fb0 bs=1280 count=1680 of=/var/tmp/turn500.raw 2>/dev/null")
log_file:write('Finished 500 turns in ' .. (os.time() - start_t) .. 's\n')
log_file:close()
f:close()
