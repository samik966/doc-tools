import { Component, type ReactNode } from 'react';

interface State {
  failed: boolean;
}

/**
 * Catches render and chunk-load failures (e.g. a tool chunk from an older
 * deploy that no longer exists) and offers a reload instead of a blank page.
 */
export class ErrorBoundary extends Component<{ children: ReactNode }, State> {
  state: State = { failed: false };

  static getDerivedStateFromError(): State {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div role="alert">
        <p>This tool couldn't be loaded. The app may have been updated.</p>
        <button type="button" onClick={() => window.location.reload()}>
          Reload
        </button>
      </div>
    );
  }
}
