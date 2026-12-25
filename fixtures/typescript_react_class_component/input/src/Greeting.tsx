import { Component } from 'react'

export class Greeting extends Component<{ name?: string }> {
  render() {
    if (this.props.name) {
      return <span>Hello {this.props.name}</span>
    }
    return <span>Hello there</span>
  }
}
