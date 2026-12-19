// Generated from crates/app/src/api.rs; do not edit by hand.

export type DateOrderChoice = "mdy" | "dmy" | "ymd";

export type ImportRequest = { utcOffsetMinutes: number | null, dateOrder: DateOrderChoice, 
/**
 * One character, or `None` to find it in the file.
 */
delimiter: string | null, };

export type FormatInfo = { id: string, label: string, };

export type ExportRequest = { 
/**
 * The id of a [`FormatInfo`].
 */
format: string, };

export type ChannelInfo = { label: string, 
/**
 * Empty when unknown.
 */
unit: string, 
/**
 * Over the whole series; `None` while the data arrives.
 */
min: number | null, max: number | null, mean: number | null, };

export type DocumentInfo = { name: string, title: string | null, model: string | null, serial: string | null, samples: number, events: number, 
/**
 * ISO 8601 with the time zone of the file.
 */
first: string | null, last: string | null, 
/**
 * Limits of the time axis: Unix seconds shifted to the time zone of the file.
 */
start: number, end: number, channels: Array<ChannelInfo>, warning: string | null, 
/**
 * What the export button offers for this document.
 */
formats: Array<FormatInfo>, };

export type Failure = { message: string, 
/**
 * The file may be readable with other import options.
 */
needsImportOptions: boolean, };

export type Startup = { 
/**
 * The file given on the command line.
 */
document: DocumentInfo | null, failure: Failure | null, 
/**
 * The interface measures itself and reports.
 */
bench: boolean, };

export type BatchProgress = { done: number, total: number, 
/**
 * File name of the input just processed.
 */
name: string, error: string | null, warning: string | null, };

export type BatchSummary = { total: number, exported: number, failed: number, };

export type ExtensionInfo = { 
/**
 * The normalised source link; empty when the installed copy is unreadable.
 */
id: string, name: string, version: string, license: string, capabilities: Array<string>, devices: Array<string>, 
/**
 * The file extensions it reads.
 */
files: Array<string>, writesToDevice: boolean, 
/**
 * Why it cannot be used.
 */
problem: string | null, };

export type DeviceInfo = { 
/**
 * Given back to start the download.
 */
id: string, label: string, };

export type DownloadEvent = { "type": "progress", done: number, 
/**
 * `None` when the logger does not say.
 */
total: number | null, } | { "type": "channels", channels: Array<ChannelInfo>, } | { "type": "samples", times: Array<number>, values: Array<Array<number | null>>, };

export type LoggerState = "connected" | "absent" | "unknown";

export type DeviceStatus = { 
/**
 * The adapter, or the port, is there.
 */
adapter: boolean, logger: LoggerState, 
/**
 * Model and serial number of the logger.
 */
label: string | null, };

export type ScreenInfo = { extension: string, id: string, title: string, };

export type ScreenValue = boolean | number | string;
