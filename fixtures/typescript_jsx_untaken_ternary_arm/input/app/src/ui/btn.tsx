export const Btn = ({ loading }: { loading?: boolean }) => (
  <button>{loading ? 'busy' : 'go'}</button>
);
