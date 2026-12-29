const Svg = (props: { title?: string }) => (
  <svg role="img">
    <title>{props.title ?? 'Loading'}</title>
  </svg>
)
export default Svg
