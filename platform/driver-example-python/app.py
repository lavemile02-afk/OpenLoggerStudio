"""Example driver in Python: the same simulated logger as `driver-example`.

Build (see README.md): componentize-py with --stub-wasi, because OLS gives a
component no WASI.
"""

from componentize_py_types import Err
from wit.exports.openlogger import driver_v0_1 as exports
from wit.imports.openlogger.driver_v0_1 import dataset, host, preview, transports, types

TIMEOUT_MS = 2000


class Port:
    """Line-based reading of a serial port: bytes past a line are kept."""

    def __init__(self, link):
        if not isinstance(link, transports.Link_SerialPort):
            raise Err(types.Error_Unsupported())
        self.serial = link.value
        self.pending = b""

    def fill(self):
        chunk = self.serial.read(512, TIMEOUT_MS)
        if not chunk:
            raise Err(types.Error_Timeout())
        self.pending += chunk

    def request(self, command):
        self.serial.write(command.encode() + b"\n")
        while b"\n" not in self.pending:
            self.fill()
        line, _, self.pending = self.pending.partition(b"\n")
        return line.decode()

    def read_recording(self, count):
        """Reads the announced bytes, previewing complete lines as they arrive."""
        shown = 0
        announced = False
        while True:
            end = self.pending[:count].rfind(b"\n") + 1
            if end > shown:
                lines = self.pending[shown:end].decode().splitlines()
                samples = Samples()
                for line in lines[1 if shown == 0 else 0 :]:
                    samples.push(line)
                shown = end
                if samples.times:
                    if not announced:
                        preview.channels(samples.channels())
                        announced = True
                    preview.samples(0, samples.times, samples.columns())
            if len(self.pending) >= count:
                break
            self.fill()
            host.progress(min(len(self.pending), count), count)
        data, self.pending = self.pending[:count], self.pending[count:]
        return data


class Samples:
    """Sample lines: a time, a level and, optionally, a temperature."""

    def __init__(self):
        self.times = []
        self.levels = []
        self.temperatures = []

    def push(self, line):
        try:
            time, level, *rest = line.split(",")
            self.times.append(int(time))
            self.levels.append(float(level))
            if rest:
                self.temperatures.append(float(rest[0]))
        except ValueError:
            raise invalid(f"bad sample line: {line}") from None
        if self.temperatures and len(self.temperatures) != len(self.times):
            raise invalid(f"bad sample line: {line}")

    def channels(self):
        channels = [dataset.Channel(0, "Water level", "water-level", "m", None)]
        if self.temperatures:
            channels.append(
                dataset.Channel(1, "Temperature", "temperature", "\u00b0C", None)
            )
        return channels

    def columns(self):
        values = [self.levels] + ([self.temperatures] if self.temperatures else [])
        return [
            dataset.Column(channel, column, [dataset.Quality.OK] * len(column))
            for channel, column in enumerate(values)
        ]

def invalid(problem):
    return Err(types.Error_InvalidData(problem))


def parse_identity(line):
    parts = line.split("|")
    if len(parts) != 4:
        raise invalid(f"bad identity line: {line}")
    return types.Identity(*parts)


def read_file(source):
    size = source.size()
    data = b""
    while len(data) < size:
        part = source.read_at(len(data), 64 * 1024)
        if not part:
            raise invalid("the file ends early")
        data += part
    return data


@exports.driver.guest
class Driver(exports.Driver):
    def identify(self, device):
        return parse_identity(Port(device).request("ID?"))

    def status(self, device):
        line = Port(device).request("STAT?")
        parts = line.split("|")
        if len(parts) != 4:
            raise invalid(f"bad status line: {line}")
        return types.DeviceState(
            state=parts[3],
            battery_percent=float(parts[1].removeprefix("battery=")),
            memory_used_percent=float(parts[2].removeprefix("memory=")),
            live=[],
        )

    def download(self, device):
        port = Port(device)
        identity = parse_identity(port.request("ID?"))
        header = port.request("READ?")
        if not header.startswith("REC "):
            raise invalid("bad REC header")
        data = port.read_recording(int(header.removeprefix("REC ")))
        blob = types.Blob("recording.sim", "application/octet-stream", data)
        return [types.Recording(identity, [blob], host.now_micros(), None)]

    def decode(self, sources, options, output):
        if not sources:
            raise invalid("no sources")
        serial = None
        samples = Samples()
        for source in sources:
            lines = read_file(source).decode().splitlines()
            if not lines:
                raise invalid("empty recording")
            header = lines[0].split(" ")
            if len(header) > 1:
                serial = header[1]
            for line in lines[1:]:
                samples.push(line)
        output.device(types.Identity("simulated", None, serial, None))
        output.time_basis(None, None)
        output.channels(samples.channels())
        output.samples(0, samples.times, samples.columns())

    def export_formats(self, sources):
        return []

    def launch_form(self, device):
        raise Err(types.Error_Unsupported())

    def check_launch(self, device, settings):
        raise Err(types.Error_Unsupported())

    def launch(self, device, settings):
        raise Err(types.Error_Unsupported())

    def stop(self, device):
        raise Err(types.Error_Unsupported())

    def actions(self, device):
        raise Err(types.Error_Unsupported())

    def run_action(self, device, id, settings):
        raise Err(types.Error_Unsupported())

    def render(self, format, sources, options):
        raise Err(types.Error_Unsupported())

    def command(self, name, device, payload):
        raise Err(types.Error_Unsupported())
