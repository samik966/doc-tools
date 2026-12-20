import { type ComponentType, lazy } from 'react';
import type { ToolManifest } from '@/features/registry';

const ready = new Map<string, ComponentType>();
const pending = new Map<string, ComponentType>();

/** Start loading a tool's code; once loaded, it renders without suspending. */
export function preloadTool(tool: ToolManifest): Promise<ComponentType> {
  return tool.load().then((module) => {
    ready.set(tool.id, module.default);
    return module.default;
  });
}

/**
 * The tool's component: the loaded one if a preload finished, so a route
 * transition captures the tool and not the loading fallback; otherwise a lazy
 * one that suspends until the code arrives.
 */
export function toolComponent(tool: ToolManifest): ComponentType {
  const loaded = ready.get(tool.id);
  if (loaded) return loaded;
  let component = pending.get(tool.id);
  if (!component) {
    component = lazy(() => preloadTool(tool).then((c) => ({ default: c })));
    pending.set(tool.id, component);
  }
  return component;
}
