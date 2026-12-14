const colors = [
  'app', 'sidebar', 'surface', 'elevated', 'primary', 'muted', 'accent',
  'action', 'on-action', 'action-hover', 'hover', 'selected', 'success',
  'success-soft', 'warning', 'warning-soft', 'error', 'error-soft', 'danger',
  'danger-hover', 'track', 'received', 'verified', 'progress', 'inactive',
  'notice', 'on-notice'
]

module.exports = {
  plugins: {
    tailwindcss: {
      content: ['./*.tsx'],
      theme: {
        colors: Object.fromEntries(colors.map(name => [name, 'var(--' + name + ')'])),
        borderColor: { DEFAULT: 'var(--border)' },
        boxShadow: { sm: 'var(--shadow)', xl: 'var(--shadow-elevated)' }
      }
    },
    autoprefixer: {}
  }
}
