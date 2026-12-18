import rawApiReference from '../generated/api-reference.json';

export interface ActorEntry {
  type_name: string;
  display_name: string;
  category: string;
  category_label: string;
  doc: string;
  default_stub: string | null;
  positional_keys: string[];
  value_prop: string | null;
  placement: string[];
  children: string;
  own_properties: string[];
  advanced: boolean;
}

export interface ActorAliasEntry {
  alias_name: string;
  target_type: string;
  doc: string;
  default_stub: string | null;
  positional_keys: string[];
  value_prop: string | null;
}

export interface EffectParamEntry {
  name: string;
  kind: string;
  unit: string;
  identity: string;
}

export interface EffectEntry {
  type_name: string;
  display_name: string;
  aliases: string[];
  params: EffectParamEntry[];
}

export interface CallableParamEntry {
  name: string;
  ty: string;
  optional: boolean;
  variadic: boolean;
  default: string | null;
  help: string;
}

export interface CallableEntry {
  name: string;
  qualified_name: string;
  category: string;
  phase: 'build' | 'frame';
  help: string;
  return_type: string;
  params: CallableParamEntry[];
}

export interface PropertyRowEntry {
  name: string;
  authored_type: string;
  runtime_kind: string;
  animated: boolean;
  assignable: boolean;
  actors: string[];
}

export interface PropertyGroupEntry {
  id: string;
  label: string;
  properties: PropertyRowEntry[];
}

export interface ApiReferenceData {
  schema_version: number;
  actors: ActorEntry[];
  aliases: ActorAliasEntry[];
  effects: EffectEntry[];
  callables: CallableEntry[];
  property_groups: PropertyGroupEntry[];
}

export const apiReference = rawApiReference as ApiReferenceData;

export const totalPropertyRows = apiReference.property_groups.reduce(
  (sum, group) => sum + group.properties.length,
  0,
);

export function formatActorSnippet(typeName: string, stub: string | null): string {
  const varName = typeName.toLowerCase().replace(/[^a-z0-9]/g, '') || 'item';
  if (!stub || !stub.trim()) {
    return `${varName}: ${typeName}`;
  }
  const trimmed = stub.trim();
  if (trimmed.startsWith('{') || trimmed.startsWith('(')) {
    return `${varName}: ${typeName} ${trimmed}`;
  }
  return `${varName}: ${typeName}, ${trimmed}`;
}

export function formatPositionalSignature(typeName: string, keys: string[]): string | null {
  if (!keys.length) return null;
  return `${typeName}(${keys.join(', ')})`;
}

export function formatCallableSignature(entry: CallableEntry): string {
  const params = entry.params
    .map((param) => {
      const prefix = param.variadic ? '...' : '';
      const opt = param.optional && param.default === null ? '?' : '';
      const def = param.default !== null ? ` = ${param.default}` : '';
      return `${prefix}${param.name}${opt}: ${param.ty}${def}`;
    })
    .join(', ');
  return `${entry.name}(${params}) -> ${entry.return_type}`;
}
